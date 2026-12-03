//! Direct LLM connector (OpenAI-compatible / Ollama / Gemini) for generating cleanup proposals.

use crate::analyzer::fmt_bytes;
use crate::model::{CleanupProposal, ScanSnapshot};
use crate::proposals::add_proposal;
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Deserialize)]
pub struct LlmRequest {
    pub provider: String, // "openai_compat" | "ollama" | "gemini"
    pub endpoint: Option<String>,
    pub api_key: Option<String>,
    pub model: String,
    pub goal: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LlmResponse {
    pub proposals: Vec<CleanupProposal>,
    pub raw_notes: String,
}

#[derive(Debug, Deserialize)]
struct RawProposal {
    title: String,
    #[serde(default = "default_tier")]
    tier: String,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    keep_path: Option<String>,
    #[serde(default)]
    estimated_bytes: u64,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    command_preview: Option<String>,
}

fn default_tier() -> String {
    "review".to_string()
}

pub fn build_compact_prompt_context(snap: &ScanSnapshot, goal: &str) -> String {
    let summary = json!({
        "goal": goal,
        "drives": snap.drives.iter().map(|d| json!({
            "root": d.root,
            "used": fmt_bytes(d.used_bytes),
            "free": fmt_bytes(d.free_bytes),
            "scanned": fmt_bytes(d.scanned_bytes),
        })).collect::<Vec<_>>(),
        "headline": {
            "safe_reclaimable": fmt_bytes(snap.summary.safe_reclaimable_bytes),
            "cross_drive_dups": fmt_bytes(snap.summary.cross_drive_user_dup_bytes),
            "same_drive_dups": fmt_bytes(snap.summary.same_drive_user_dup_bytes),
            "dev_build_folders": fmt_bytes(snap.summary.dev_build_bytes),
            "multi_version": fmt_bytes(snap.summary.multi_version_bytes),
            "archive_extracted": fmt_bytes(snap.summary.archive_extracted_bytes),
        },
        "top_folders": snap.top_folders_by_drive.iter().map(|(k, v)| {
            (k.clone(), json!(v.iter().take(12).map(|f| json!({ "path": f.path, "size": fmt_bytes(f.bytes), "bytes": f.bytes })).collect::<Vec<_>>()))
        }).collect::<serde_json::Map<String, Value>>(),
        "safe_caches": snap.safe_reclaimable.categories.iter().map(|c| json!({
            "category": c.category,
            "size": fmt_bytes(c.bytes),
            "bytes": c.bytes,
            "top": c.top_locations.iter().take(4).map(|l| json!({"path": l.path, "bytes": l.bytes})).collect::<Vec<_>>()
        })).collect::<Vec<_>>(),
        "overlapping_folders": snap.duplicates.overlapping_folders.iter().take(10).map(|p| json!({
            "dir_a": p.dir_a,
            "dir_b": p.dir_b,
            "shared_files": p.shared_files,
            "shared_bytes": p.shared_bytes,
        })).collect::<Vec<_>>(),
        "top_cross_drive_dups": snap.duplicates.cross_drive_user.iter().take(10).map(|g| json!({
            "name": g.name,
            "count": g.count,
            "reclaimable_bytes": g.reclaimable_bytes,
            "keep": g.suggested_keep,
            "others": g.copies.iter().filter(|c| c.path != g.suggested_keep).take(3).map(|c| &c.path).collect::<Vec<_>>()
        })).collect::<Vec<_>>(),
        "dev_build_folders": snap.review_candidates.dev_build_folders.iter().take(10).map(|d| json!({
            "kind": d.kind,
            "path": d.path,
            "bytes": d.bytes,
        })).collect::<Vec<_>>(),
        "multi_version": snap.review_candidates.multi_version_groups.iter().take(8).map(|g| json!({
            "product": g.product_key,
            "reclaimable_bytes": g.reclaimable_bytes,
            "items": g.items.iter().map(|i| json!({"path": i.path, "version": i.version, "bytes": i.size})).collect::<Vec<_>>()
        })).collect::<Vec<_>>(),
        "archive_pairs": snap.review_candidates.archive_extracted_pairs.iter().take(8).collect::<Vec<_>>(),
    });

    format!(
        "Analyze this Windows C:/D: disk scan and propose concrete cleanup actions.\n\
         Respond ONLY with a JSON array (no extra text) of 3 to 8 proposal objects, each with:\n\
         {{\"title\": string, \"tier\": \"safe\"|\"review\"|\"caution\", \"paths\": [string], \"keep_path\": string|null, \"estimated_bytes\": integer, \"rationale\": string, \"command_preview\": string}}.\n\
         Never propose deleting C:\\Windows, WinSxS, Windows\\Installer, or pagefile/hiberfil directly.\n\
         Scan data:\n{}",
        serde_json::to_string(&summary).unwrap_or_default()
    )
}

fn run_curl_post(url: &str, headers: &[String], body: &str) -> Result<String> {
    let mut cmd = Command::new("curl.exe");
    cmd.arg("-sS")
        .arg("--max-time")
        .arg("90")
        .arg("-X")
        .arg("POST")
        .arg(url)
        .arg("-H")
        .arg("Content-Type: application/json");

    for h in headers {
        cmd.arg("-H").arg(h);
    }

    cmd.arg("--data-binary")
        .arg("@-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().context("Failed to spawn curl.exe")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(body.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("curl.exe failed: {}", err));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn extract_json_array(raw: &str) -> Option<Vec<RawProposal>> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Vec<RawProposal>>(trimmed) {
        return Some(v);
    }
    // Strip markdown code fence or locate outer [...]
    let start = trimmed.find('[')?;
    let end = trimmed.rfind(']')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<Vec<RawProposal>>(&trimmed[start..=end]).ok()
}

pub fn request_proposals(
    data_dir: &Path,
    snap: &ScanSnapshot,
    req: &LlmRequest,
) -> Result<LlmResponse> {
    let goal = req
        .goal
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Reclaim maximum space safely while preserving active projects and keeping one copy of important files.");

    let prompt = build_compact_prompt_context(snap, goal);
    let provider = req.provider.to_ascii_lowercase();

    let (raw_text, source_tag) = if provider == "gemini" {
        let api_key = req
            .api_key
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow!("Gemini API key is required"))?;
        let base = req
            .endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("https://generativelanguage.googleapis.com/v1beta");
        let url = format!(
            "{}/models/{}:generateContent",
            base.trim_end_matches('/'),
            req.model.trim()
        );
        let payload = json!({
            "contents": [{ "parts": [{ "text": prompt }] }],
            "generationConfig": { "temperature": 0.2 }
        });
        let headers = vec![format!("x-goog-api-key: {}", api_key)];
        let resp_str = run_curl_post(&url, &headers, &payload.to_string())?;
        let v: Value = serde_json::from_str(&resp_str)
            .with_context(|| format!("Invalid Gemini JSON response: {}", &resp_str[..resp_str.len().min(300)]))?;
        if let Some(err) = v.get("error") {
            return Err(anyhow!("Gemini API error: {}", err));
        }
        let text = v["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .unwrap_or(&resp_str)
            .to_string();
        (text, format!("llm:gemini/{}", req.model))
    } else {
        // OpenAI-compatible (Ollama, OpenAI, LM Studio, OpenRouter)
        let default_url = if provider == "ollama" {
            "http://localhost:11434/v1/chat/completions"
        } else {
            "https://api.openai.com/v1/chat/completions"
        };
        let url = req
            .endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(default_url);
        let payload = json!({
            "model": req.model.trim(),
            "temperature": 0.2,
            "messages": [
                { "role": "system", "content": "You are a cautious Windows storage engineer. Output only valid JSON." },
                { "role": "user", "content": prompt }
            ]
        });
        let mut headers = Vec::new();
        if let Some(k) = req.api_key.as_deref().filter(|s| !s.trim().is_empty()) {
            headers.push(format!("Authorization: Bearer {}", k));
        }
        let resp_str = run_curl_post(url, &headers, &payload.to_string())?;
        let v: Value = serde_json::from_str(&resp_str)
            .with_context(|| format!("Invalid LLM JSON response: {}", &resp_str[..resp_str.len().min(300)]))?;
        if let Some(err) = v.get("error") {
            return Err(anyhow!("LLM API error: {}", err));
        }
        let text = v["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or(&resp_str)
            .to_string();
        (text, format!("llm:{}", req.model))
    };

    let parsed = extract_json_array(&raw_text)
        .ok_or_else(|| anyhow!("LLM did not return a valid JSON proposal array. Raw output: {}", &raw_text[..raw_text.len().min(500)]))?;

    let mut created = Vec::with_capacity(parsed.len());
    for item in parsed {
        let saved = add_proposal(
            data_dir,
            item.title,
            item.tier,
            item.paths,
            item.keep_path,
            item.estimated_bytes,
            item.rationale,
            item.command_preview,
            source_tag.clone(),
        )?;
        created.push(saved);
    }

    Ok(LlmResponse {
        proposals: created,
        raw_notes: raw_text,
    })
}
