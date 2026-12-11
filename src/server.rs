//! Clean embedded HTTP/1.1 API server for llms-drive-analyzer.

use crate::ai;
use anyhow::Result;
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

pub fn run_server(port: u16) -> Result<()> {
    let addr = format!("127.0.0.1:{}", port);
    let listener = TcpListener::bind(&addr)?;
    eprintln!("[llms-drive-analyzer] HTTP API listening at http://{}", addr);

    for stream in listener.incoming().flatten() {
        std::thread::spawn(move || {
            let _ = handle_client(stream);
        });
    }
    Ok(())
}

const UI_HTML: &str = include_str!("../assets/ui.html");
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADER_LINES: usize = 64;

fn percent_decode(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len());
    let raw = s.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'+' {
            bytes.push(b' ');
            i += 1;
        } else if raw[i] == b'%' && i + 2 < raw.len() {
            if let Ok(hex) = u8::from_str_radix(
                std::str::from_utf8(&raw[i + 1..i + 3]).unwrap_or(""),
                16,
            ) {
                bytes.push(hex);
                i += 3;
                continue;
            }
            bytes.push(raw[i]);
            i += 1;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (percent_decode(k), percent_decode(v)))
        .collect()
}

fn send_json<T: Serialize>(stream: &mut TcpStream, status: &str, payload: &T) -> Result<()> {
    let body = serde_json::to_vec(payload)?;
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        status,
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(&body)?;
    Ok(())
}

fn handle_client(mut stream: TcpStream) -> Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let target = parts[1];
    let (path, query_str) = target.split_once('?').unwrap_or((target, ""));
    let query = parse_query(query_str);

    let mut content_len = 0usize;
    let mut header_count = 0usize;
    loop {
        header_count += 1;
        if header_count > MAX_HEADER_LINES {
            return send_json(
                &mut stream,
                "431 Request Header Fields Too Large",
                &json!({ "error": "Too many HTTP headers" }),
            );
        }
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line == "\r\n" || line == "\n" || line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }

    if content_len > MAX_BODY_BYTES {
        return send_json(
            &mut stream,
            "413 Payload Too Large",
            &json!({ "error": "Request body exceeds 4 MiB limit" }),
        );
    }

    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        reader.read_exact(&mut body)?;
    }

    match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => {
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                UI_HTML.len()
            );
            stream.write_all(header.as_bytes())?;
            stream.write_all(UI_HTML.as_bytes())?;
            Ok(())
        }
        ("GET", "/api/health") => send_json(&mut stream, "200 OK", &json!({ "ok": true })),
        ("POST", "/api/llm/advise") => {
            let req: crate::llm::LlmRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_json(&mut stream, "400 Bad Request", &json!({ "error": e.to_string() })),
            };
            let bundle = ai::run_audit(false, &[]);
            let hw = crate::hardware::probe_hardware_and_capacity();
            match crate::llm::request_ecosystem_advice(&bundle, Some(&hw), &req) {
                Ok(resp) => send_json(&mut stream, "200 OK", &resp),
                Err(e) => send_json(&mut stream, "502 Bad Gateway", &json!({ "error": e.to_string() })),
            }
        }
        ("GET", "/api/hardware") => {
            let hw = crate::hardware::probe_hardware_and_capacity();
            send_json(&mut stream, "200 OK", &hw)
        }
        ("POST", "/api/ai/scan") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
            let deep = v.get("deep").and_then(|x| x.as_bool()).unwrap_or(false);
            let roots: Vec<PathBuf> = v
                .get("roots")
                .and_then(|x| x.as_array())
                .map(|arr| arr.iter().filter_map(|s| s.as_str().map(PathBuf::from)).collect())
                .unwrap_or_default();
            let bundle = ai::run_audit(deep, &roots);
            send_json(&mut stream, "200 OK", &bundle)
        }
        ("GET", "/api/ai/diff") => {
            let a = query.get("a").cloned().unwrap_or_default();
            let b = query.get("b").cloned().unwrap_or_default();
            match ai::compute_file_diff(&a, &b) {
                Ok((unified, lines)) => send_json(
                    &mut stream,
                    "200 OK",
                    &json!({ "unified_diff": unified, "lines": lines }),
                ),
                Err(e) => send_json(&mut stream, "400 Bad Request", &json!({ "error": e.to_string() })),
            }
        }
        ("POST", "/api/ai/toggle-plugin") => {
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
            let plugin_name = v.get("plugin_name").and_then(|x| x.as_str()).unwrap_or("");
            let enabled = v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(true);
            let cfg_override = v.get("config_path").and_then(|x| x.as_str()).map(PathBuf::from);
            match ai::toggle_plugin(plugin_name, enabled, cfg_override) {
                Ok(cfg_path) => send_json(
                    &mut stream,
                    "200 OK",
                    &json!({ "ok": true, "plugin_name": plugin_name, "enabled": enabled, "config_path": cfg_path }),
                ),
                Err(e) => send_json(&mut stream, "400 Bad Request", &json!({ "error": e.to_string() })),
            }
        }
        _ => send_json(&mut stream, "404 Not Found", &json!({ "error": "Not Found" })),
    }
}
