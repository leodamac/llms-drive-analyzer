//! Cohesive AI Ecosystem domain: cross-platform discovery, config validation, and multi-harness drift.

pub mod backup;
pub mod catalog;
pub mod drift;
pub mod validator;
pub mod wiki;

pub use backup::{create_backup, delete_backup, list_backups, restore_backup, BackupEntry};
pub use catalog::{AiScanProgress, AiScanReport};
pub use drift::{compute_file_diff, sync_drift_file, MultiHarnessReport, OverlapKind};
pub use validator::{DiagSeverity, DoctorReport};
pub use wiki::{export_okf_wiki, render_summary_markdown};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiAuditBundle {
    pub scan: AiScanReport,
    pub doctor: DoctorReport,
    pub multi_harness: MultiHarnessReport,
}

pub fn run_audit(deep: bool, roots: &[PathBuf]) -> AiAuditBundle {
    run_audit_with_progress(deep, roots, None)
}

pub fn run_audit_with_progress(
    deep: bool,
    roots: &[PathBuf],
    progress: Option<&AiScanProgress>,
) -> AiAuditBundle {
    audit(deep, roots, progress, true)
}

pub(crate) fn audit(deep: bool, roots: &[PathBuf], progress: Option<&AiScanProgress>, include_diffs: bool) -> AiAuditBundle {
    let scan = if deep {
        catalog::scan_ai_deep_with_progress(roots, progress)
    } else {
        catalog::scan_ai_normal_with_progress(roots, progress)
    };
    if let Some(p) = progress {
        p.set_phase("VALIDATING CONFIGS");
    }
    let doctor = validator::run_doctor(&scan.artifacts);
    if let Some(p) = progress {
        p.set_phase("ANALYZING DRIFT");
    }
    let multi_harness = drift::analyze_multi_harness(&scan.artifacts, include_diffs);
    if let Some(p) = progress {
        p.set_phase("DONE");
    }
    AiAuditBundle {
        scan,
        doctor,
        multi_harness,
    }
}

pub fn default_antigravity_config_path() -> Result<PathBuf> {
    let home = dirs::home_dir()
        .ok_or_else(|| anyhow!("Unable to resolve user home directory for Antigravity config.json"))?;
    Ok(home.join(".gemini").join("config").join("config.json"))
}

pub fn toggle_plugin(
    plugin_name: &str,
    enabled: bool,
    config_override: Option<PathBuf>,
) -> Result<PathBuf> {
    if plugin_name.trim().is_empty() {
        return Err(anyhow!("plugin_name must not be empty"));
    }
    let cfg_path = match config_override {
        Some(p) => p,
        None => default_antigravity_config_path()?,
    };
    drift::toggle_antigravity_plugin(&cfg_path, plugin_name, enabled)?;
    Ok(cfg_path)
}
