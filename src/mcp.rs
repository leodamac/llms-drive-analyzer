//! MCP stdio server (JSON-RPC 2.0) + Antigravity MCP App (SEP-1865).
//! IMPORTANT: stdout is strictly reserved for newline-delimited JSON-RPC responses.

use crate::analyzer::{
    build_snapshot_and_index, fmt_bytes, load_folder_index, load_snapshot,
    save_snapshot_and_index, seed_default_proposals,
};
use crate::model::{CleanupProposal, ScanSnapshot};
use crate::proposals::{
    add_proposal, delete_proposal, generate_cleanup_script, load_proposals,
    merge_heuristic_proposals, update_status,
};
use crate::scanner::scan_roots;
use crate::server::{browse_index, search_index_and_snapshot};
use anyhow::Result;
use serde_json::{json, Value};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

const DEFAULT_MCP_APP_HTML: &str = include_str!("../assets/mcp_app.html");
const UI_RESOURCE_URI: &str = "ui://drive-analyzer/app.html";

pub fn run_mcp_stdio(data_dir: PathBuf, ui_html_override: Option<PathBuf>) -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line_res in stdin.lock().lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[mcp] stdin error: {}", e);
                break;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(resp_line) = handle_json_rpc_line(trimmed, &data_dir, ui_html_override.as_deref()) {
            writeln!(out, "{}", resp_line)?;
            out.flush()?;
        }
    }
    Ok(())
}

fn load_mcp_app_html(override_path: Option<&Path>) -> String {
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
    DEFAULT_MCP_APP_HTML.to_string()
}

pub fn handle_json_rpc_line(
    line: &str,
    data_dir: &Path,
    ui_html_override: Option<&Path>,
) -> Option<String> {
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

    // Notifications (no id) require no response
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {
                "tools": {},
                "resources": {},
                "prompts": {}
            },
            "serverInfo": {
                "name": "drive-analyzer",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tool_definitions()),
        "tools/call" => call_tool(&params, data_dir),
        "resources/list" => Ok(json!({
            "resources": [{
                "uri": UI_RESOURCE_URI,
                "name": "Drive Analyzer App",
                "description": "Interactive disk space, duplicate, folder explorer, and cleanup proposal dashboard",
                "mimeType": "text/html;profile=mcp-app",
                "_meta": {
                    "ui": { "prefersBorder": false }
                }
            }]
        })),
        "resources/read" => {
            let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("");
            if uri == UI_RESOURCE_URI {
                let html = load_mcp_app_html(ui_html_override);
                Ok(json!({
                    "contents": [{
                        "uri": UI_RESOURCE_URI,
                        "mimeType": "text/html;profile=mcp-app",
                        "text": html,
                        "_meta": {
                            "ui": { "prefersBorder": false }
                        }
                    }]
                }))
            } else {
                Err((-32602, format!("Unknown resource URI: {}", uri)))
            }
        }
        "prompts/list" => Ok(json!({
            "prompts": [{
                "name": "analyze_and_propose_cleanups",
                "description": "Inspect C:\\ and D:\\ drive space, duplicates, and caches via MCP tools and submit tiered cleanup proposals to the UI.",
                "arguments": [{
                    "name": "goal",
                    "description": "Optional user goal (e.g. 'free 150 GB on C: without touching active projects')",
                    "required": false
                }]
            }]
        })),
        "prompts/get" => {
            let goal = params
                .get("arguments")
                .and_then(|a| a.get("goal"))
                .and_then(|g| g.as_str())
                .unwrap_or("Identify the highest-impact safe cleanups, exact duplicates, and stale build/cache folders while preserving active projects.");
            Ok(json!({
                "description": "Analyze scanned drive data and push structured cleanup proposals into the Drive Analyzer UI",
                "messages": [{
                    "role": "user",
                    "content": {
                        "type": "text",
                        "text": format!(
                            "Goal: {}\n\nUse `get_space_summary`, `get_duplicates`, `get_reclaimable`, and `browse_folder` to inspect the current scan. Then call `propose_cleanup` for each concrete recommendation (with accurate `tier`: safe/review/caution, `paths`, optional `keep_path`, `estimated_bytes`, and `rationale`), and open or update the UI via `open_drive_dashboard`.",
                            goal
                        )
                    }
                }]
            }))
        }
        _ => Err((-32601, format!("Method not found: {}", method))),
    };

    let payload = match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
        Err((code, msg)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } }),
    };
    Some(payload.to_string())
}

fn tool_definitions() -> Value {
    json!({
        "tools": [
            {
                "name": "open_drive_dashboard",
                "title": "Drive Analyzer",
                "description": "Open the interactive Drive Analyzer UI showing C:/D: space usage, duplicates, folder explorer, and cleanup proposals.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "tab": { "type": "string", "description": "Optional initial tab: proposals, overview, explorer, duplicates, redundancies" }
                    }
                },
                "_meta": {
                    "ui": { "resourceUri": UI_RESOURCE_URI },
                    "com.google.antigravity/ui": {
                        "entrypoints": [
                            { "type": "aux_pane", "title": "Drive Analyzer" },
                            { "type": "global", "title": "Drive Analyzer" }
                        ]
                    }
                }
            },
            {
                "name": "app_get_dashboard_data",
                "title": "App Refresh Data",
                "description": "App-only tool returning compact dashboard snapshot and proposals.",
                "inputSchema": { "type": "object", "properties": {} },
                "_meta": {
                    "ui": { "visibility": ["app"] }
                }
            },
            {
                "name": "scan_drives",
                "title": "Scan Drives",
                "description": "Run a fast read-only Rust scan and 3-stage BLAKE3 duplicate analysis across the given roots (defaults to C:\\ and D:\\).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "roots": { "type": "array", "items": { "type": "string" }, "description": "Roots to scan, e.g. [\"C:\\\\\", \"D:\\\\\"]" },
                        "min_dup_mb": { "type": "number", "description": "Minimum file size in MB for duplicate hashing (default 1.0)" }
                    }
                }
            },
            {
                "name": "get_space_summary",
                "title": "Get Space Summary",
                "description": "Get drive capacity/used/free stats, file category breakdown, top folders, and key directory drilldowns from the latest scan.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "browse_folder",
                "title": "Browse Folder",
                "description": "Inspect immediate subfolders and largest files inside any scanned folder path (omit or pass empty string for drive roots).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Folder path to inspect, e.g. D:\\Documents\\Trabajo\\personal\\SavageWindRecomp\\build" }
                    }
                }
            },
            {
                "name": "get_duplicates",
                "title": "Get Exact Duplicates",
                "description": "Query exact BLAKE3 duplicate files and overlapping folder pairs.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "enum": ["cross_drive", "same_drive", "overlapping_folders", "app_pkg"], "description": "Duplicate category to inspect" },
                        "query": { "type": "string", "description": "Optional substring filter on filename or path" },
                        "min_mb": { "type": "number", "description": "Optional minimum reclaimable size in MB" },
                        "limit": { "type": "integer", "description": "Max items to return (default 25)" }
                    }
                }
            },
            {
                "name": "get_reclaimable",
                "title": "Get Reclaimable Candidates",
                "description": "Return safe caches, archive+extracted pairs, multi-version software, heavy dev build folders, large installers, and system info.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "search_files",
                "title": "Search Scanned Files & Folders",
                "description": "Search indexed folders and large files by substring.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "limit": { "type": "integer" }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "propose_cleanup",
                "title": "Propose Cleanup Action",
                "description": "Submit a structured cleanup proposal into the Drive Analyzer UI for the user to review, approve, or dismiss.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "tier": { "type": "string", "enum": ["safe", "review", "caution"] },
                        "paths": { "type": "array", "items": { "type": "string" }, "description": "Paths proposed for removal/cleanup" },
                        "keep_path": { "type": "string", "description": "Optional path to keep when deduplicating" },
                        "estimated_bytes": { "type": "integer" },
                        "rationale": { "type": "string" },
                        "command_preview": { "type": "string", "description": "Optional safe PowerShell preview command" },
                        "source": { "type": "string", "description": "Origin tag, e.g. 'antigravity'" }
                    },
                    "required": ["title", "tier", "paths", "estimated_bytes", "rationale"]
                }
            },
            {
                "name": "list_proposals",
                "title": "List Proposals",
                "description": "List all heuristic, LLM, and user cleanup proposals with their approval status.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "update_proposal_status",
                "title": "Update Proposal Status",
                "description": "Approve, dismiss, or reset a cleanup proposal to pending.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "status": { "type": "string", "enum": ["pending", "approved", "dismissed"] }
                    },
                    "required": ["id", "status"]
                }
            },
            {
                "name": "delete_proposal",
                "title": "Delete Proposal",
                "description": "Remove a proposal entry from the proposals list.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" }
                    },
                    "required": ["id"]
                }
            },
            {
                "name": "generate_cleanup_script",
                "title": "Generate Safe Cleanup Script",
                "description": "Generate a dry-run-by-default PowerShell script using Windows Recycle Bin for approved proposals. Never executes deletions.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "only_approved": { "type": "boolean", "description": "If true (default), include only approved proposals" }
                    }
                }
            }
        ]
    })
}

fn compact_dashboard_payload(snap: Option<&ScanSnapshot>, proposals: &[CleanupProposal], tab: Option<&str>) -> Value {
    let Some(s) = snap else {
        return json!({
            "empty": true,
            "initial_tab": tab.unwrap_or("proposals"),
            "proposals": proposals,
            "message": "No scan snapshot found yet. Click 'Scan C:\\ & D:\\' or call `scan_drives`."
        });
    };

    // Keep strictly under 1 MiB trajectory cap (~100-250 KB)
    let top_folders: serde_json::Map<String, Value> = s
        .top_folders_by_drive
        .iter()
        .map(|(k, v)| (k.clone(), json!(v.iter().take(20).collect::<Vec<_>>())))
        .collect();

    let top_files: serde_json::Map<String, Value> = s
        .top_files_by_drive
        .iter()
        .map(|(k, v)| (k.clone(), json!(v.iter().take(20).collect::<Vec<_>>())))
        .collect();

    json!({
        "empty": false,
        "initial_tab": tab.unwrap_or("proposals"),
        "generated_at": s.generated_at,
        "roots": s.roots,
        "summary": s.summary,
        "drives": s.drives,
        "categories_by_drive": s.categories_by_drive,
        "top_folders_by_drive": top_folders,
        "drilldowns": s.drilldowns,
        "top_files_by_drive": top_files,
        "duplicates": {
            "summary": s.duplicates.summary,
            "overlapping_folders": s.duplicates.overlapping_folders.iter().take(25).collect::<Vec<_>>(),
            "cross_drive_user": s.duplicates.cross_drive_user.iter().take(30).collect::<Vec<_>>(),
            "same_drive_user": s.duplicates.same_drive_user.iter().take(30).collect::<Vec<_>>(),
        },
        "safe_reclaimable": s.safe_reclaimable,
        "review_candidates": {
            "archive_extracted_reclaimable_bytes": s.review_candidates.archive_extracted_reclaimable_bytes,
            "archive_extracted_pairs": s.review_candidates.archive_extracted_pairs.iter().take(25).collect::<Vec<_>>(),
            "multi_version_reclaimable_bytes": s.review_candidates.multi_version_reclaimable_bytes,
            "multi_version_groups": s.review_candidates.multi_version_groups.iter().take(20).collect::<Vec<_>>(),
            "dev_build_bytes": s.review_candidates.dev_build_bytes,
            "dev_build_folders": s.review_candidates.dev_build_folders.iter().take(25).collect::<Vec<_>>(),
            "large_installers_bytes": s.review_candidates.large_installers_bytes,
            "large_installers": s.review_candidates.large_installers.iter().take(25).collect::<Vec<_>>(),
        },
        "system_info": s.system_info,
        "proposals": proposals,
    })
}

fn ok_tool(text: String, structured: Value) -> Result<Value, (i32, String)> {
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured
    }))
}

fn call_tool(params: &Value, data_dir: &Path) -> Result<Value, (i32, String)> {
    let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

    match name {
        "open_drive_dashboard" | "app_get_dashboard_data" => {
            let tab = args.get("tab").and_then(|t| t.as_str());
            let snap = load_snapshot(data_dir);
            let props = load_proposals(data_dir);
            let payload = compact_dashboard_payload(snap.as_ref(), &props, tab);
            let summary_txt = if let Some(s) = &snap {
                format!(
                    "Drive Analyzer ready ({} drives scanned at {}). Safe reclaimable: {}, Cross-drive dups: {}, Same-drive dups: {}, Proposals: {}.",
                    s.drives.len(),
                    s.generated_at,
                    fmt_bytes(s.summary.safe_reclaimable_bytes),
                    fmt_bytes(s.summary.cross_drive_user_dup_bytes),
                    fmt_bytes(s.summary.same_drive_user_dup_bytes),
                    props.len()
                )
            } else {
                "Drive Analyzer dashboard opened (no scan snapshot yet — run `scan_drives` to populate).".to_string()
            };
            ok_tool(summary_txt, payload)
        }
        "scan_drives" => {
            let roots: Vec<String> = args
                .get("roots")
                .and_then(|r| r.as_array())
                .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                .filter(|v: &Vec<String>| !v.is_empty())
                .unwrap_or_else(|| vec![r"C:\".to_string(), r"D:\".to_string()]);
            let min_dup_mb = args.get("min_dup_mb").and_then(|v| v.as_f64()).unwrap_or(1.0);
            let min_bytes = (min_dup_mb * 1024.0 * 1024.0) as u64;

            let scan_out = scan_roots(&roots, 8);
            let (snap, idx) = build_snapshot_and_index(&scan_out, min_bytes, 6);
            let heur = seed_default_proposals(&snap);
            save_snapshot_and_index(data_dir, &snap, &idx)
                .and_then(|_| merge_heuristic_proposals(data_dir, heur).map(|_| ()))
                .map_err(|e| (-32000, format!("Failed saving scan data: {}", e)))?;

            let props = load_proposals(data_dir);
            let summary_txt = format!(
                "Scanned {} roots. Safe reclaimable: {}, Cross-drive dups: {}, Same-drive dups: {}.",
                snap.drives.len(),
                fmt_bytes(snap.summary.safe_reclaimable_bytes),
                fmt_bytes(snap.summary.cross_drive_user_dup_bytes),
                fmt_bytes(snap.summary.same_drive_user_dup_bytes),
            );
            ok_tool(summary_txt, compact_dashboard_payload(Some(&snap), &props, None))
        }
        "get_space_summary" => {
            let Some(s) = load_snapshot(data_dir) else {
                return ok_tool("No scan found. Call `scan_drives` first.".to_string(), json!({ "empty": true }));
            };
            let structured = json!({
                "generated_at": s.generated_at,
                "summary": s.summary,
                "drives": s.drives,
                "categories_by_drive": s.categories_by_drive,
                "top_folders_by_drive": s.top_folders_by_drive,
                "drilldowns": s.drilldowns,
                "top_files_by_drive": s.top_files_by_drive,
            });
            ok_tool(serde_json::to_string_pretty(&structured).unwrap_or_default(), structured)
        }
        "browse_folder" => {
            let path = args.get("path").and_then(|p| p.as_str()).unwrap_or("");
            let Some(idx) = load_folder_index(data_dir) else {
                return ok_tool("No folder index found. Call `scan_drives` first.".to_string(), json!({ "empty": true }));
            };
            let res = serde_json::to_value(browse_index(&idx, path)).unwrap_or_else(|_| json!({}));
            ok_tool(serde_json::to_string_pretty(&res).unwrap_or_default(), res)
        }
        "get_duplicates" => {
            let Some(s) = load_snapshot(data_dir) else {
                return ok_tool("No scan found. Call `scan_drives` first.".to_string(), json!({ "empty": true }));
            };
            let kind = args.get("kind").and_then(|k| k.as_str()).unwrap_or("cross_drive");
            let q = args
                .get("query")
                .and_then(|v| v.as_str())
                .map(|v| v.to_ascii_lowercase())
                .unwrap_or_default();
            let min_bytes = (args.get("min_mb").and_then(|v| v.as_f64()).unwrap_or(0.0) * 1024.0 * 1024.0) as u64;
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(25) as usize;

            let items = match kind {
                "overlapping_folders" => {
                    let list: Vec<_> = s
                        .duplicates
                        .overlapping_folders
                        .iter()
                        .filter(|p| {
                            p.shared_bytes >= min_bytes
                                && (q.is_empty()
                                    || p.dir_a.to_ascii_lowercase().contains(&q)
                                    || p.dir_b.to_ascii_lowercase().contains(&q))
                        })
                        .take(limit)
                        .collect();
                    json!(list)
                }
                "same_drive" => {
                    let list: Vec<_> = s
                        .duplicates
                        .same_drive_user
                        .iter()
                        .filter(|g| {
                            g.reclaimable_bytes >= min_bytes
                                && (q.is_empty()
                                    || g.name.to_ascii_lowercase().contains(&q)
                                    || g.copies.iter().any(|c| c.path.to_ascii_lowercase().contains(&q)))
                        })
                        .take(limit)
                        .collect();
                    json!(list)
                }
                "app_pkg" => {
                    let list: Vec<_> = s
                        .duplicates
                        .app_pkg_groups
                        .iter()
                        .filter(|g| g.reclaimable_bytes >= min_bytes)
                        .take(limit)
                        .collect();
                    json!(list)
                }
                _ => {
                    let list: Vec<_> = s
                        .duplicates
                        .cross_drive_user
                        .iter()
                        .filter(|g| {
                            g.reclaimable_bytes >= min_bytes
                                && (q.is_empty()
                                    || g.name.to_ascii_lowercase().contains(&q)
                                    || g.copies.iter().any(|c| c.path.to_ascii_lowercase().contains(&q)))
                        })
                        .take(limit)
                        .collect();
                    json!(list)
                }
            };
            let structured = json!({
                "kind": kind,
                "summary": s.duplicates.summary,
                "items": items
            });
            ok_tool(serde_json::to_string_pretty(&structured).unwrap_or_default(), structured)
        }
        "get_reclaimable" => {
            let Some(s) = load_snapshot(data_dir) else {
                return ok_tool("No scan found. Call `scan_drives` first.".to_string(), json!({ "empty": true }));
            };
            let structured = json!({
                "safe_reclaimable": s.safe_reclaimable,
                "review_candidates": s.review_candidates,
                "system_info": s.system_info,
            });
            ok_tool(serde_json::to_string_pretty(&structured).unwrap_or_default(), structured)
        }
        "search_files" => {
            let q = args
                .get("query")
                .and_then(|v| v.as_str())
                .map(|v| v.to_ascii_lowercase())
                .unwrap_or_default();
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let idx = load_folder_index(data_dir);
            let snap = load_snapshot(data_dir);
            let res = search_index_and_snapshot(idx.as_ref(), snap.as_ref(), &q, limit);
            ok_tool(serde_json::to_string_pretty(&res).unwrap_or_default(), res)
        }
        "propose_cleanup" => {
            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .ok_or((-32602, "Missing `title`".to_string()))?
                .to_string();
            let tier = args.get("tier").and_then(|v| v.as_str()).unwrap_or("review").to_string();
            let paths: Vec<String> = args
                .get("paths")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            let keep_path = args.get("keep_path").and_then(|v| v.as_str()).map(String::from);
            let estimated_bytes = args.get("estimated_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
            let rationale = args.get("rationale").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let command_preview = args.get("command_preview").and_then(|v| v.as_str()).map(String::from);
            let source = args
                .get("source")
                .and_then(|v| v.as_str())
                .unwrap_or("antigravity")
                .to_string();

            let created = add_proposal(
                data_dir,
                title,
                tier,
                paths,
                keep_path,
                estimated_bytes,
                rationale,
                command_preview,
                source,
            )
            .map_err(|e| (-32000, e.to_string()))?;

            let val = serde_json::to_value(&created).unwrap_or_else(|_| json!({}));
            ok_tool(
                format!("Added proposal '{}' ({}) to UI.", created.title, fmt_bytes(created.estimated_bytes)),
                val,
            )
        }
        "list_proposals" => {
            let props = load_proposals(data_dir);
            let val = json!({ "proposals": props });
            ok_tool(serde_json::to_string_pretty(&val).unwrap_or_default(), val)
        }
        "update_proposal_status" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let status = args.get("status").and_then(|v| v.as_str()).unwrap_or("pending");
            let updated = update_status(data_dir, id, status).map_err(|e| (-32000, e.to_string()))?;
            let val = json!({ "updated": updated });
            ok_tool(serde_json::to_string_pretty(&val).unwrap_or_default(), val)
        }
        "delete_proposal" => {
            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let deleted = delete_proposal(data_dir, id).map_err(|e| (-32000, e.to_string()))?;
            let val = json!({ "deleted": deleted });
            ok_tool(serde_json::to_string_pretty(&val).unwrap_or_default(), val)
        }
        "generate_cleanup_script" => {
            let only_approved = args
                .get("only_approved")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let props = load_proposals(data_dir);
            let script = generate_cleanup_script(&props, only_approved);
            ok_tool(script.clone(), json!({ "script": script, "only_approved": only_approved }))
        }
        _ => Err((-32601, format!("Unknown tool: {}", name))),
    }
}
