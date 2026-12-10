//! Clean MCP stdio server (JSON-RPC 2.0) for llms-drive-analyzer.

use crate::ai;
use anyhow::Result;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

const UI_HTML: &str = include_str!("../assets/ui.html");
const UI_RESOURCE_URI: &str = "ui://llms-drive-analyzer/app.html";

pub fn run_mcp_stdio() -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line_res in stdin.lock().lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(resp_line) = handle_json_rpc_line(trimmed) {
            writeln!(out, "{}", resp_line)?;
            out.flush()?;
        }
    }
    Ok(())
}

pub fn handle_json_rpc_line(line: &str) -> Option<String> {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Some(
                json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Parse error: {}", e) }
                })
                .to_string(),
            );
        }
    };

    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {}, "resources": {} },
            "serverInfo": {
                "name": "llms-drive-analyzer",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tool_definitions()),
        "tools/call" => call_tool(&params),
        "resources/list" => Ok(json!({
            "resources": [{
                "uri": UI_RESOURCE_URI,
                "name": "LLMs Drive Analyzer App",
                "description": "Interactive AI ecosystem, Config Doctor, Drift Diff, and Hardware Capacity dashboard",
                "mimeType": "text/html;profile=mcp-app"
            }]
        })),
        "resources/read" => {
            let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("");
            if uri == UI_RESOURCE_URI {
                Ok(json!({
                    "contents": [{
                        "uri": UI_RESOURCE_URI,
                        "mimeType": "text/html;profile=mcp-app",
                        "text": UI_HTML
                    }]
                }))
            } else {
                Err((-32602, format!("Unknown resource URI: {}", uri)))
            }
        }
        _ => Err((-32601, format!("Method not found: {}", method))),
    };

    let resp = match result {
        Ok(val) => json!({ "jsonrpc": "2.0", "id": id, "result": val }),
        Err((code, msg)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } })
        }
    };
    Some(resp.to_string())
}

fn tool_definitions() -> Value {
    json!({
        "tools": [
            {
                "name": "scan_ai_ecosystem",
                "description": "Scan cross-platform AI harnesses, local LLM runtimes/routers, skills, rules, plugins, hooks, MCPs, and models (normal or deep scan), plus multi-harness overlap/drift analysis.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "deep": { "type": "boolean", "default": false },
                        "roots": { "type": "array", "items": { "type": "string" } }
                    }
                }
            },
            {
                "name": "run_ai_doctor",
                "description": "Run the AI Config Doctor / Spec Linter to detect misconfigured MCPs, plugins, skills, rules, hooks, legacy formats, and hardcoded secrets.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "deep": { "type": "boolean", "default": false },
                        "roots": { "type": "array", "items": { "type": "string" } }
                    }
                }
            },
            {
                "name": "get_ai_drift_diff",
                "description": "Compute a git-style unified diff between two drifted AI files.",
                "inputSchema": {
                    "type": "object",
                    "required": ["path_a", "path_b"],
                    "properties": {
                        "path_a": { "type": "string" },
                        "path_b": { "type": "string" }
                    }
                }
            },
            {
                "name": "toggle_ai_plugin",
                "description": "Enable or disable an Antigravity plugin in config.json.",
                "inputSchema": {
                    "type": "object",
                    "required": ["plugin_name", "enabled"],
                    "properties": {
                        "plugin_name": { "type": "string" },
                        "enabled": { "type": "boolean" },
                        "config_path": { "type": "string" }
                    }
                }
            },
            {
                "name": "get_hardware_and_capacity",
                "description": "Profile local CPU, RAM, GPU/VRAM, live LLM runtime ports, run a ~300ms micro-benchmark (RAM GB/s, CPU GFLOPS, Disk MB/s), and calculate local LLM parameter capacity.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "export_ai_wiki",
                "description": "Generate an agent-friendly OKF (Open Knowledge Format) Markdown Wiki + llms.txt from the AI ecosystem audit and hardware capacity profile.",
                "inputSchema": {
                    "type": "object",
                    "required": ["out_dir"],
                    "properties": {
                        "out_dir": { "type": "string" },
                        "deep": { "type": "boolean", "default": false }
                    }
                }
            }
        ]
    })
}

fn ok_tool(text: String, structured: Value) -> Result<Value, (i32, String)> {
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured
    }))
}

fn call_tool(params: &Value) -> Result<Value, (i32, String)> {
    let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

    match name {
        "scan_ai_ecosystem" => {
            let deep = args.get("deep").and_then(|v| v.as_bool()).unwrap_or(false);
            let roots: Vec<PathBuf> = args
                .get("roots")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str().map(PathBuf::from)).collect())
                .unwrap_or_default();
            let bundle = ai::run_audit(deep, &roots);
            let val = serde_json::to_value(&bundle).unwrap_or_else(|_| json!({}));
            ok_tool(
                format!(
                    "AI {} scan: {} artifacts (~{} tokens), {} multi-harness groups ({} drifted).{}",
                    bundle.scan.mode,
                    bundle.scan.total_artifacts,
                    bundle.scan.total_tokens_est,
                    bundle.multi_harness.total_groups,
                    bundle.multi_harness.drifted_count,
                    if bundle.scan.offer_deep_scan { " Tip: call with deep=true to scan all drives." } else { "" }
                ),
                val,
            )
        }
        "run_ai_doctor" => {
            let deep = args.get("deep").and_then(|v| v.as_bool()).unwrap_or(false);
            let roots: Vec<PathBuf> = args
                .get("roots")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str().map(PathBuf::from)).collect())
                .unwrap_or_default();
            let bundle = ai::run_audit(deep, &roots);
            let val = serde_json::to_value(&bundle.doctor).unwrap_or_else(|_| json!({}));
            ok_tool(
                format!(
                    "AI Doctor: {} errors, {} warnings, {} infos across {} artifacts.",
                    bundle.doctor.errors,
                    bundle.doctor.warnings,
                    bundle.doctor.infos,
                    bundle.scan.total_artifacts
                ),
                val,
            )
        }
        "get_ai_drift_diff" => {
            let path_a = args.get("path_a").and_then(|v| v.as_str()).unwrap_or("");
            let path_b = args.get("path_b").and_then(|v| v.as_str()).unwrap_or("");
            let (unified, lines) =
                ai::compute_file_diff(path_a, path_b).map_err(|e| (-32000, e.to_string()))?;
            ok_tool(
                unified.clone(),
                json!({ "unified_diff": unified, "lines": lines }),
            )
        }
        "toggle_ai_plugin" => {
            let plugin_name = args
                .get("plugin_name")
                .and_then(|v| v.as_str())
                .ok_or((-32602, "Missing `plugin_name`".to_string()))?;
            let enabled = args
                .get("enabled")
                .and_then(|v| v.as_bool())
                .ok_or((-32602, "Missing `enabled`".to_string()))?;
            let cfg_override = args.get("config_path").and_then(|v| v.as_str()).map(PathBuf::from);
            let cfg_path = ai::toggle_plugin(plugin_name, enabled, cfg_override)
                .map_err(|e| (-32000, e.to_string()))?;
            ok_tool(
                format!("Set `{}` enabled={} in {}", plugin_name, enabled, cfg_path.display()),
                json!({ "plugin_name": plugin_name, "enabled": enabled, "config_path": cfg_path }),
            )
        }
        "get_hardware_and_capacity" => {
            let hw = crate::hardware::probe_hardware_and_capacity();
            let val = serde_json::to_value(&hw).unwrap_or_else(|_| json!({}));
            ok_tool(
                format!(
                    "Hardware: {} ({} threads, {:.1} GB RAM, {} GPUs) | RAM BW: {:.1} GB/s | CPU: {:.1} GFLOPS.",
                    hw.cpu_brand,
                    hw.logical_cores,
                    hw.ram_total_gb,
                    hw.gpus.len(),
                    hw.benchmark.ram_bandwidth_gb_s,
                    hw.benchmark.cpu_fp32_gflops
                ),
                val,
            )
        }
        "export_ai_wiki" => {
            let out_dir = args
                .get("out_dir")
                .and_then(|v| v.as_str())
                .ok_or((-32602, "Missing `out_dir`".to_string()))?;
            let deep = args.get("deep").and_then(|v| v.as_bool()).unwrap_or(false);
            let bundle = ai::run_audit(deep, &[]);
            let hw = crate::hardware::probe_hardware_and_capacity();
            let dir = ai::export_okf_wiki(std::path::Path::new(out_dir), &bundle, Some(&hw))
                .map_err(|e| (-32000, e.to_string()))?;
            ok_tool(
                format!("Exported OKF Agent Wiki + llms.txt to {}", dir.display()),
                json!({ "out_dir": dir, "files": ["llms.txt", "index.md", "harnesses.md", "doctor.md", "drift.md", "hardware.md", "log.md"] }),
            )
        }
        _ => Err((-32601, format!("Unknown tool: {}", name))),
    }
}
