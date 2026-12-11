#![allow(dead_code)]
//! Lightweight LLM client (Ollama, OpenAI-compatible, Google Gemini) using system `curl`
//! to analyze AI ecosystem audits, Config Doctor errors, drift, and hardware capacity.

use crate::ai::AiAuditBundle;
use crate::hardware::HardwareReport;
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LlmRequest {
    pub provider: String, // "ollama" | "openai" | "gemini"
    pub endpoint: String,
    pub model: String,
    pub api_key: Option<String>,
    pub goal: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmAdviceResponse {
    pub provider: String,
    pub model: String,
    pub advice_markdown: String,
}

pub fn request_ecosystem_advice(
    bundle: &AiAuditBundle,
    hw: Option<&HardwareReport>,
    req: &LlmRequest,
) -> Result<LlmAdviceResponse> {
    let goal: String = req.goal.chars().take(1000).collect();
    let summary = json!({
        "mode": bundle.scan.mode,
        "total_artifacts": bundle.scan.total_artifacts,
        "total_tokens_est": bundle.scan.total_tokens_est,
        "by_harness": bundle.scan.by_harness,
        "doctor_errors": bundle.doctor.errors,
        "doctor_warnings": bundle.doctor.warnings,
        "top_diagnostics": bundle.doctor.diagnostics.iter().take(12).map(|d| json!({
            "severity": d.severity.as_str(), "rule": d.rule_id, "harness": d.harness
        })).collect::<Vec<_>>(),
        "drifted_groups": bundle.multi_harness.drifted_count,
        "mirrored_groups": bundle.multi_harness.mirrored_count,
        "hardware": hw.map(|h| json!({
            "cpu": h.cpu_brand.chars().take(100).collect::<String>(),
            "ram_gb": h.ram_total_gb,
            "gpu_count": h.gpus.len(),
            "ram_bw_gb_s": h.benchmark.ram_bandwidth_gb_s,
            "disk_cold_mb_s": h.benchmark.disk_cold_read_mb_s,
            "disk_cached_mb_s": h.benchmark.disk_cached_read_mb_s,
        }))
    });

    let prompt = format!(
        "Goal: {}\n\nAudit Summary JSON:\n{}\n\nProvide concise, actionable recommendations to fix Config Doctor errors, resolve multi-harness drift safely, and optimize local LLM usage.",
        goal,
        serde_json::to_string(&summary)?
    );

    let (url, body, auth_header) = match req.provider.to_lowercase().as_str() {
        "gemini" => {
            let key = req
                .api_key
                .as_deref()
                .filter(|k| !k.trim().is_empty())
                .ok_or_else(|| anyhow!("Gemini requires an api_key"))?;
            let url = format!(
                "{}/models/{}:generateContent?key={}",
                req.endpoint.trim_end_matches('/'),
                req.model,
                key
            );
            let body = json!({
                "contents": [{ "parts": [{ "text": prompt }] }]
            });
            (url, body, None)
        }
        _ => {
            // Ollama / OpenAI-compatible `/v1/chat/completions`
            let body = json!({
                "model": req.model,
                "messages": [
                    { "role": "system", "content": "You are an expert AI harness and local LLM infrastructure engineer." },
                    { "role": "user", "content": prompt }
                ]
            });
            let auth = req
                .api_key
                .as_deref()
                .filter(|k| !k.trim().is_empty())
                .map(|k| format!("Authorization: Bearer {}", k));
            (req.endpoint.clone(), body, auth)
        }
    };

    let mut cmd = Command::new("curl");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args([
        "-sS",
        "-f",
        "--max-time",
        "45",
        "-H",
        "Content-Type: application/json",
        "--data-binary",
        "@-",
    ]);
    if let Some(h) = auth_header {
        cmd.args(["-H", &h]);
    }
    cmd.arg(&url)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().context("Failed to spawn curl for LLM request")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(body.to_string().as_bytes())?;
    }
    let out = child
        .wait_with_output()
        .context("Failed waiting for curl LLM request")?;
    if !out.status.success() {
        return Err(anyhow!(
            "LLM HTTP request failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }

    let val: Value = serde_json::from_slice(&out.stdout).context("Invalid JSON from LLM endpoint")?;
    let advice = val["choices"][0]["message"]["content"]
        .as_str()
        .or_else(|| val["candidates"][0]["content"]["parts"][0]["text"].as_str())
        .unwrap_or("No text response returned by model.")
        .to_string();

    Ok(LlmAdviceResponse {
        provider: req.provider.clone(),
        model: req.model.clone(),
        advice_markdown: advice,
    })
}
