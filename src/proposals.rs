//! Proposal storage and safe Recycle-Bin-first PowerShell script generator.

use crate::model::CleanupProposal;
use crate::platform::iso_now_utc;
use anyhow::Result;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static PROPOSAL_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn proposals_path(data_dir: &Path) -> PathBuf {
    data_dir.join("proposals.json")
}

pub fn load_proposals(data_dir: &Path) -> Vec<CleanupProposal> {
    let path = proposals_path(data_dir);
    let Ok(text) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_proposals(data_dir: &Path, proposals: &[CleanupProposal]) -> Result<()> {
    fs::create_dir_all(data_dir)?;
    let path = proposals_path(data_dir);
    let json = serde_json::to_string_pretty(proposals)?;
    fs::write(path, json)?;
    Ok(())
}

pub fn next_proposal_id(prefix: &str) -> String {
    let seq = PROPOSAL_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{}-{}-{}", prefix, ts, seq)
}

pub fn default_command_preview(paths: &[String]) -> String {
    if paths.is_empty() {
        return "# No paths attached".to_string();
    }
    let mut lines = vec![
        "Add-Type -AssemblyName Microsoft.VisualBasic".to_string(),
        "# Moves listed paths to Recycle Bin (reversible):".to_string(),
    ];
    for p in paths.iter().take(6) {
        let escaped = p.replace('\'', "''");
        lines.push(format!(
            "if (Test-Path -LiteralPath '{0}') {{ if (Test-Path -LiteralPath '{0}' -PathType Container) {{ [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory('{0}','OnlyErrorDialogs','SendToRecycleBin') }} else {{ [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile('{0}','OnlyErrorDialogs','SendToRecycleBin') }} }}",
            escaped
        ));
    }
    if paths.len() > 6 {
        lines.push(format!("# ... plus {} more path(s)", paths.len() - 6));
    }
    lines.join("\n")
}

#[allow(clippy::too_many_arguments)]
pub fn add_proposal(
    data_dir: &Path,
    title: String,
    tier: String,
    paths: Vec<String>,
    keep_path: Option<String>,
    estimated_bytes: u64,
    rationale: String,
    command_preview: Option<String>,
    source: String,
) -> Result<CleanupProposal> {
    let mut list = load_proposals(data_dir);
    let norm_tier = match tier.to_ascii_lowercase().as_str() {
        "safe" => "safe",
        "caution" => "caution",
        _ => "review",
    }
    .to_string();

    let cmd = command_preview
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default_command_preview(&paths));

    let item = CleanupProposal {
        id: next_proposal_id("prop"),
        title,
        tier: norm_tier,
        paths,
        keep_path,
        estimated_bytes,
        rationale,
        command_preview: cmd,
        status: "pending".to_string(),
        source,
        created_at: iso_now_utc(),
    };
    list.insert(0, item.clone());
    save_proposals(data_dir, &list)?;
    Ok(item)
}

pub fn update_status(data_dir: &Path, id: &str, status: &str) -> Result<Option<CleanupProposal>> {
    let norm = match status.to_ascii_lowercase().as_str() {
        "approved" => "approved",
        "dismissed" => "dismissed",
        "executed" => "executed",
        _ => "pending",
    };
    let mut list = load_proposals(data_dir);
    let mut updated = None;
    for p in &mut list {
        if p.id == id {
            p.status = norm.to_string();
            updated = Some(p.clone());
            break;
        }
    }
    if updated.is_some() {
        save_proposals(data_dir, &list)?;
    }
    Ok(updated)
}

pub fn delete_proposal(data_dir: &Path, id: &str) -> Result<bool> {
    let mut list = load_proposals(data_dir);
    let before = list.len();
    list.retain(|p| p.id != id);
    if list.len() != before {
        save_proposals(data_dir, &list)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Replace old `heuristic` proposals while preserving any LLM or user-created proposals
/// and any approved/dismissed status on matching heuristic titles.
pub fn merge_heuristic_proposals(
    data_dir: &Path,
    heuristics: Vec<CleanupProposal>,
) -> Result<Vec<CleanupProposal>> {
    let existing = load_proposals(data_dir);
    let mut old_status: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut non_heuristic: Vec<CleanupProposal> = Vec::new();

    for p in existing {
        if p.source == "heuristic" {
            old_status.insert(p.title.clone(), p.status);
        } else {
            non_heuristic.push(p);
        }
    }

    let mut merged = non_heuristic;
    for mut h in heuristics {
        if let Some(st) = old_status.get(&h.title) {
            h.status = st.clone();
        }
        merged.push(h);
    }

    save_proposals(data_dir, &merged)?;
    Ok(merged)
}

/// Generate a safe, reviewable PowerShell script that moves targeted paths to the Recycle Bin.
/// Never executes any deletion.
pub fn generate_cleanup_script(proposals: &[CleanupProposal], only_approved: bool) -> String {
    let selected: Vec<&CleanupProposal> = proposals
        .iter()
        .filter(|p| !only_approved || p.status == "approved")
        .collect();

    let mut out = String::new();
    out.push_str("# Drive Analyzer — Safe Recycle-Bin Cleanup Script\n");
    out.push_str(&format!("# Generated: {}\n", iso_now_utc()));
    out.push_str("# SAFETY: Uses Windows Recycle Bin (SendToRecycleBin) by default.\n");
    out.push_str("# Run without -Execute first to preview (dry-run).\n\n");
    out.push_str("param([switch]$Execute)\n\n");
    out.push_str("Add-Type -AssemblyName Microsoft.VisualBasic\n\n");
    out.push_str("function Move-ToRecycleBin([string]$TargetPath) {\n");
    out.push_str("    if (-not (Test-Path -LiteralPath $TargetPath)) {\n");
    out.push_str("        Write-Host \"[SKIP - Missing] $TargetPath\" -ForegroundColor DarkGray\n");
    out.push_str("        return\n");
    out.push_str("    }\n");
    out.push_str("    if (-not $Execute) {\n");
    out.push_str("        Write-Host \"[DRY-RUN] Would move to Recycle Bin: $TargetPath\" -ForegroundColor Yellow\n");
    out.push_str("        return\n");
    out.push_str("    }\n");
    out.push_str("    if (Test-Path -LiteralPath $TargetPath -PathType Container) {\n");
    out.push_str("        [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory($TargetPath, 'OnlyErrorDialogs', 'SendToRecycleBin')\n");
    out.push_str("    } else {\n");
    out.push_str("        [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($TargetPath, 'OnlyErrorDialogs', 'SendToRecycleBin')\n");
    out.push_str("    }\n");
    out.push_str("    Write-Host \"[RECYCLED] $TargetPath\" -ForegroundColor Green\n");
    out.push_str("}\n\n");

    if selected.is_empty() {
        out.push_str("# No proposals matched the filter (approve proposals in the UI first).\n");
        return out;
    }

    for p in selected {
        out.push_str(&format!(
            "# === [{}] {} (est. {:.2} GB, source: {}) ===\n",
            p.tier.to_uppercase(),
            p.title,
            p.estimated_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
            p.source
        ));
        if let Some(keep) = &p.keep_path {
            out.push_str(&format!("# KEEP: {}\n", keep));
        }
        out.push_str(&format!("# Rationale: {}\n", p.rationale.replace('\n', " ")));
        for path in &p.paths {
            let escaped = path.replace('\'', "''");
            out.push_str(&format!("Move-ToRecycleBin '{}'\n", escaped));
        }
        out.push('\n');
    }

    out.push_str("if (-not $Execute) {\n");
    out.push_str("    Write-Host \"Dry-run complete. Re-run with -Execute to move listed items to the Recycle Bin.\" -ForegroundColor Cyan\n");
    out.push_str("}\n");
    out
}
