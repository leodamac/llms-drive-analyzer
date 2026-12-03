//! Embedded multi-threaded HTTP/1.1 server for the standalone interactive Web UI.

use crate::analyzer::{
    build_snapshot_and_index_with_progress, load_folder_index, load_snapshot,
    save_snapshot_and_index, seed_default_proposals,
};
use crate::llm::{request_proposals, LlmRequest};
use crate::model::{FolderEntry, FolderIndex, ScanProgress, ScanSnapshot};
use crate::proposals::{
    add_proposal, delete_proposal, generate_cleanup_script, load_proposals,
    merge_heuristic_proposals, update_status,
};
use crate::scanner::scan_roots_with_progress;
use anyhow::Result;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DEFAULT_UI_HTML: &str = include_str!("../assets/ui.html");

struct AppState {
    data_dir: PathBuf,
    ui_html_override: Option<PathBuf>,
    snapshot: RwLock<Option<ScanSnapshot>>,
    folder_index: RwLock<Option<FolderIndex>>,
    scan_progress: Arc<ScanProgress>,
}

#[derive(Deserialize)]
struct ScanRequest {
    roots: Option<Vec<String>>,
    min_dup_mb: Option<f64>,
    workers: Option<usize>,
    hash_workers: Option<usize>,
}

#[derive(Deserialize)]
struct NewProposalReq {
    title: String,
    tier: Option<String>,
    paths: Vec<String>,
    keep_path: Option<String>,
    estimated_bytes: Option<u64>,
    rationale: String,
    command_preview: Option<String>,
    source: Option<String>,
}

#[derive(Deserialize)]
struct UpdateStatusReq {
    id: String,
    status: String,
}

pub fn run_server(
    data_dir: PathBuf,
    port: u16,
    ui_html_override: Option<PathBuf>,
) -> Result<()> {
    fs::create_dir_all(&data_dir)?;
    let snap = load_snapshot(&data_dir);
    let idx = load_folder_index(&data_dir);

    let state = Arc::new(AppState {
        data_dir,
        ui_html_override,
        snapshot: RwLock::new(snap),
        folder_index: RwLock::new(idx),
        scan_progress: Arc::new(ScanProgress::new()),
    });

    let addr = format!("127.0.0.1:{}", port);
    let listener = TcpListener::bind(&addr)?;
    eprintln!("[drive-analyzer] Web UI listening at http://{}", addr);

    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let st = Arc::clone(&state);
                std::thread::spawn(move || {
                    let _ = handle_client(s, &st);
                });
            }
            Err(e) => {
                eprintln!("[server] accept error: {}", e);
            }
        }
    }
    Ok(())
}

fn percent_decode(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len());
    let raw = s.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        match raw[i] {
            b'+' => {
                bytes.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < raw.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2])) {
                    bytes.push((hi << 4) | lo);
                    i += 3;
                } else {
                    bytes.push(raw[i]);
                    i += 1;
                }
            }
            b => {
                bytes.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_query(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for part in query.split('&') {
        if part.is_empty() {
            continue;
        }
        if let Some((k, v)) = part.split_once('=') {
            map.insert(percent_decode(k), percent_decode(v));
        } else {
            map.insert(percent_decode(part), String::new());
        }
    }
    map
}

fn send_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        status,
        content_type,
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn send_json(stream: &mut TcpStream, status: &str, val: &impl Serialize) -> Result<()> {
    let body = serde_json::to_vec(val)?;
    send_response(stream, status, "application/json; charset=utf-8", &body)
}

fn load_ui_html(override_path: Option<&Path>) -> String {
    if let Some(p) = override_path {
        if let Ok(text) = fs::read_to_string(p) {
            return text;
        }
    }
    if let Ok(env_p) = std::env::var("DRIVE_ANALYZER_UI_HTML") {
        if let Ok(text) = fs::read_to_string(env_p) {
            return text;
        }
    }
    DEFAULT_UI_HTML.to_string()
}

fn handle_client(mut stream: TcpStream, state: &Arc<AppState>) -> Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = req_line.split_whitespace().collect();
    if parts.len() < 2 {
        return send_response(&mut stream, "400 Bad Request", "text/plain", b"Bad Request");
    }
    let method = parts[0];
    let target = parts[1];
    let (path, query_str) = target.split_once('?').unwrap_or((target, ""));
    let query = parse_query(query_str);

    let mut content_len: usize = 0;
    loop {
        let mut hline = String::new();
        if reader.read_line(&mut hline)? == 0 {
            break;
        }
        let htrimmed = hline.trim();
        if htrimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = htrimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }

    let mut body = vec![0u8; content_len.min(4 * 1024 * 1024)];
    if !body.is_empty() {
        reader.read_exact(&mut body)?;
    }

    match (method, path) {
        ("GET", "/") => {
            let html = load_ui_html(state.ui_html_override.as_deref());
            send_response(&mut stream, "200 OK", "text/html; charset=utf-8", html.as_bytes())
        }
        ("GET", "/api/snapshot") => {
            let guard = state.snapshot.read();
            if let Some(snap) = guard.as_ref() {
                send_json(&mut stream, "200 OK", snap)
            } else {
                send_json(&mut stream, "200 OK", &json!({ "empty": true }))
            }
        }
        ("GET", "/api/status") => {
            let st = state.scan_progress.snapshot();
            send_json(&mut stream, "200 OK", &st)
        }
        ("GET", "/api/browse") => {
            let req_path = query.get("path").map(|s| s.as_str()).unwrap_or("");
            let guard = state.folder_index.read();
            let Some(idx) = guard.as_ref() else {
                return send_json(&mut stream, "200 OK", &json!({ "empty": true, "subdirs": [], "top_files": [] }));
            };
            let entry = browse_index(idx, req_path);
            send_json(&mut stream, "200 OK", &entry)
        }
        ("GET", "/api/search") => {
            let q = query.get("q").map(|s| s.to_ascii_lowercase()).unwrap_or_default();
            let res = search_index_and_snapshot(
                state.folder_index.read().as_ref(),
                state.snapshot.read().as_ref(),
                &q,
                100,
            );
            send_json(&mut stream, "200 OK", &res)
        }
        ("GET", "/api/proposals") => {
            let props = load_proposals(&state.data_dir);
            send_json(&mut stream, "200 OK", &props)
        }
        ("POST", "/api/proposals") => {
            let req: NewProposalReq = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_json(&mut stream, "400 Bad Request", &json!({"error": e.to_string()})),
            };
            let created = add_proposal(
                &state.data_dir,
                req.title,
                req.tier.unwrap_or_else(|| "review".to_string()),
                req.paths,
                req.keep_path,
                req.estimated_bytes.unwrap_or(0),
                req.rationale,
                req.command_preview,
                req.source.unwrap_or_else(|| "user".to_string()),
            )?;
            send_json(&mut stream, "200 OK", &created)
        }
        ("POST", "/api/proposals/status") => {
            let req: UpdateStatusReq = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_json(&mut stream, "400 Bad Request", &json!({"error": e.to_string()})),
            };
            let updated = update_status(&state.data_dir, &req.id, &req.status)?;
            send_json(&mut stream, "200 OK", &json!({ "updated": updated }))
        }
        ("DELETE", "/api/proposals") => {
            let id = query.get("id").map(|s| s.as_str()).unwrap_or("");
            let ok = delete_proposal(&state.data_dir, id)?;
            send_json(&mut stream, "200 OK", &json!({ "deleted": ok }))
        }
        ("GET", "/api/proposals/script") => {
            let only_approved = query
                .get("only_approved")
                .map(|v| v != "false" && v != "0")
                .unwrap_or(true);
            let props = load_proposals(&state.data_dir);
            let script = generate_cleanup_script(&props, only_approved);
            send_response(
                &mut stream,
                "200 OK",
                "text/plain; charset=utf-8",
                script.as_bytes(),
            )
        }
        ("POST", "/api/scan") => {
            let req: ScanRequest = serde_json::from_slice(&body).unwrap_or(ScanRequest {
                roots: None,
                min_dup_mb: None,
                workers: None,
                hash_workers: None,
            });
            let roots = req
                .roots
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| vec![r"C:\".to_string(), r"D:\".to_string()]);
            if !state.scan_progress.try_start(roots.len(), 0) {
                return send_json(&mut stream, "409 Conflict", &json!({"error": "Scan already running"}));
            }
            let st_bg = Arc::clone(state);
            std::thread::spawn(move || {
                let min_bytes = (req.min_dup_mb.unwrap_or(1.0) * 1024.0 * 1024.0) as u64;
                let workers = req.workers.unwrap_or(8);
                let hash_workers = req.hash_workers.unwrap_or(6);

                let scan_out = scan_roots_with_progress(&roots, workers, Some(&st_bg.scan_progress));
                let (snap, idx) = build_snapshot_and_index_with_progress(
                    &scan_out,
                    min_bytes,
                    hash_workers,
                    Some(&st_bg.scan_progress),
                );
                st_bg
                    .scan_progress
                    .set_phase("saving", "Saving snapshot, folder index, and proposals...");
                let heur = seed_default_proposals(&snap);
                if let Err(e) = save_snapshot_and_index(&st_bg.data_dir, &snap, &idx)
                    .and_then(|_| merge_heuristic_proposals(&st_bg.data_dir, heur).map(|_| ()))
                {
                    st_bg.scan_progress.finish_err(&e.to_string());
                    return;
                }
                *st_bg.snapshot.write() = Some(snap);
                *st_bg.folder_index.write() = Some(idx);
                st_bg.scan_progress.finish_ok("Scan complete");
            });
            send_json(&mut stream, "202 Accepted", &json!({"started": true}))
        }
        ("POST", "/api/llm/propose") => {
            let req: LlmRequest = match serde_json::from_slice(&body) {
                Ok(r) => r,
                Err(e) => return send_json(&mut stream, "400 Bad Request", &json!({"error": e.to_string()})),
            };
            let snap_opt = state.snapshot.read().clone();
            let Some(snap) = snap_opt else {
                return send_json(&mut stream, "400 Bad Request", &json!({"error": "No scan snapshot found. Run a scan first."}));
            };
            match request_proposals(&state.data_dir, &snap, &req) {
                Ok(resp) => send_json(&mut stream, "200 OK", &resp),
                Err(e) => send_json(&mut stream, "502 Bad Gateway", &json!({"error": e.to_string()})),
            }
        }
        _ => send_response(&mut stream, "404 Not Found", "text/plain", b"Not Found"),
    }
}

pub fn browse_index(idx: &FolderIndex, req_path: &str) -> ValueWrapper {
    let trimmed = req_path.trim();
    if trimmed.is_empty() {
        let roots: Vec<_> = idx
            .roots
            .iter()
            .filter_map(|r| idx.nodes.get(&r.to_ascii_lowercase()))
            .map(|n| json!({ "name": n.path, "path": n.path, "bytes": n.bytes, "files": n.files }))
            .collect();
        return ValueWrapper(json!({
            "path": "",
            "subdirs": roots,
            "top_files": [],
        }));
    }

    let mut norm = trimmed.replace('/', "\\");
    if norm.len() == 2 && norm.as_bytes()[1] == b':' {
        norm.push('\\');
    } else if norm.len() > 3 {
        norm = norm.trim_end_matches('\\').to_string();
    }
    let key = norm.to_ascii_lowercase();
    if let Some(entry) = idx.nodes.get(&key) {
        ValueWrapper(serde_json::to_value(entry).unwrap_or_else(|_| json!({})))
    } else {
        ValueWrapper(json!({
            "path": norm,
            "not_found": true,
            "subdirs": [],
            "top_files": [],
        }))
    }
}

pub struct ValueWrapper(serde_json::Value);
impl Serialize for ValueWrapper {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

pub fn search_index_and_snapshot(
    idx: Option<&FolderIndex>,
    snap: Option<&ScanSnapshot>,
    q_lower: &str,
    limit: usize,
) -> serde_json::Value {
    if q_lower.is_empty() {
        return json!({ "folders": [], "files": [] });
    }
    let mut folders = Vec::new();
    let mut files = Vec::new();

    if let Some(index) = idx {
        let mut f_cands: Vec<&FolderEntry> = index
            .nodes
            .values()
            .filter(|n| n.path.to_ascii_lowercase().contains(q_lower))
            .collect();
        f_cands.sort_by_key(|a| std::cmp::Reverse(a.bytes));
        for f in f_cands.into_iter().take(limit) {
            folders.push(json!({ "path": f.path, "bytes": f.bytes, "files": f.files }));
        }

        let mut seen_files = std::collections::HashSet::new();
        for node in index.nodes.values() {
            for fl in &node.top_files {
                if fl.path.to_ascii_lowercase().contains(q_lower) && seen_files.insert(fl.path.clone()) {
                    files.push(fl.clone());
                }
            }
        }
    }

    if let Some(s) = snap {
        for list in s.top_files_by_drive.values() {
            for fl in list {
                if fl.path.to_ascii_lowercase().contains(q_lower)
                    && !files.iter().any(|x| x.path == fl.path)
                {
                    files.push(fl.clone());
                }
            }
        }
    }

    files.sort_by_key(|a| std::cmp::Reverse(a.size));
    files.truncate(limit);
    json!({ "folders": folders, "files": files })
}
