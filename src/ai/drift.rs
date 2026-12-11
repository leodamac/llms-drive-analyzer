//! Multi-harness awareness, symlink/shadowing detection, `similar` git-diff for drift, and safe actions.

use super::catalog::{AiArtifact, AiArtifactKind, AiScope};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use similar::{ChangeTag, TextDiff};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverlapKind {
    /// Intentionally linked via symlink/junction across harnesses (healthy).
    SymlinkedMultiHarness,
    /// Identical content copied across 2+ harnesses (suggest SSOT symlink/manifest, NOT blind delete).
    MirroredMultiHarness,
    /// Same artifact name across harnesses/scopes with DIFFERENT content (shows git diff).
    DriftedMultiHarness,
    /// Same name in Global and Project (one shadows/overrides the other).
    PrecedenceShadow,
    /// Identical copy repeated across multiple projects (suggest central catalog).
    MultiProjectCopy,
}

impl OverlapKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SymlinkedMultiHarness => "Symlinked Multi-Harness (Healthy)",
            Self::MirroredMultiHarness => "Mirrored Multi-Harness (SSOT Candidate)",
            Self::DriftedMultiHarness => "Drifted (Out of Sync)",
            Self::PrecedenceShadow => "Precedence Shadow (Global vs Project)",
            Self::MultiProjectCopy => "Repeated Across Projects",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffLine {
    pub tag: String, // "+", "-", " "
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlapGroup {
    pub canonical_name: String,
    pub kind: String,
    pub overlap_kind: OverlapKind,
    pub harnesses: Vec<String>,
    pub paths: Vec<String>,
    pub recommendation: String,
    pub unified_diff: Option<String>,
    pub diff_lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiHarnessReport {
    pub total_groups: usize,
    pub drifted_count: usize,
    pub mirrored_count: usize,
    pub shadow_count: usize,
    pub symlinked_count: usize,
    pub groups: Vec<OverlapGroup>,
}

const MAX_DIFF_BYTES: u64 = 2 * 1024 * 1024;

/// Computes a git-style unified diff + structured lines between two text files using `similar`.
pub fn compute_file_diff(path_a: &str, path_b: &str) -> Result<(String, Vec<DiffLine>)> {
    let read_text = |path| -> Result<String> {
        use std::io::Read;
        let mut bytes = Vec::new();
        let file = fs::File::open(path).with_context(|| format!("Failed opening {path}"))?;
        file.take(MAX_DIFF_BYTES + 1).read_to_end(&mut bytes)?;
        anyhow::ensure!(bytes.len() as u64 <= MAX_DIFF_BYTES, "File exceeds 2 MiB diff limit");
        String::from_utf8(bytes).context("Diff requires UTF-8 text")
    };
    let text_a = read_text(path_a)?;
    let text_b = read_text(path_b)?;
    let diff = TextDiff::configure().timeout(std::time::Duration::from_secs(2)).diff_lines(&text_a, &text_b);
    let unified = diff
        .unified_diff()
        .context_radius(3)
        .header(path_a, path_b)
        .to_string();

    let mut lines = Vec::new();
    for change in diff.iter_all_changes() {
        let tag = match change.tag() {
            ChangeTag::Delete => "-",
            ChangeTag::Insert => "+",
            ChangeTag::Equal => " ",
        };
        lines.push(DiffLine {
            tag: tag.to_string(),
            text: change.to_string(),
        });
        if lines.len() >= 400 {
            break;
        }
    }
    Ok((unified, lines))
}

/// Analyzes multi-harness overlaps, symlinks, precedence shadowing, and content drift.
pub fn analyze_multi_harness(artifacts: &[AiArtifact], include_diffs: bool) -> MultiHarnessReport {
    let mut by_key: HashMap<(String, AiArtifactKind), Vec<&AiArtifact>> = HashMap::new();
    for a in artifacts {
        if a.kind == AiArtifactKind::LocalModel {
            continue;
        }
        by_key
            .entry((a.canonical_name.to_lowercase(), a.kind))
            .or_default()
            .push(a);
    }

    let mut groups = Vec::new();
    for ((_name_l, kind), items) in by_key {
        if items.len() < 2 {
            continue;
        }

        let harnesses_set: HashSet<String> =
            items.iter().map(|i| i.harness.as_str().to_string()).collect();
        let scopes_set: HashSet<AiScope> = items.iter().map(|i| i.scope).collect();
        let hashes_set: HashSet<String> = items
            .iter()
            .filter_map(|i| i.blake3_hash.clone())
            .collect();
        let any_symlink = items.iter().any(|i| i.is_symlink);

        let mut sorted = items.clone();
        sorted.sort_by_key(|a| std::cmp::Reverse(a.mtime));

        let (overlap_kind, recommendation, unified_diff, diff_lines) =
            if hashes_set.len() > 1 {
                // Content drift! Compute git diff between newest and oldest.
                let newest = &sorted[0].path;
                let oldest = &sorted[sorted.len() - 1].path;
                let (udiff, dlines) = if include_diffs {
                    compute_file_diff(oldest, newest).map(|(diff, lines)| (Some(diff), lines)).unwrap_or_default()
                } else {
                    (None, Vec::new())
                };
                (
                    OverlapKind::DriftedMultiHarness,
                    format!(
                        "Content drifted across {} copies. Newest is `{}`. Review diff and sync.",
                        sorted.len(),
                        newest
                    ),
                    udiff,
                    dlines,
                )
            } else if any_symlink && harnesses_set.len() > 1 {
                (
                    OverlapKind::SymlinkedMultiHarness,
                    "Healthy: shared across harnesses via symlink/junction.".to_string(),
                    None,
                    Vec::new(),
                )
            } else if scopes_set.contains(&AiScope::Global)
                && scopes_set.contains(&AiScope::Project)
            {
                (
                    OverlapKind::PrecedenceShadow,
                    "Defined in both Global and Project scope. Project copy shadows Global."
                        .to_string(),
                    None,
                    Vec::new(),
                )
            } else if harnesses_set.len() > 1 {
                (
                    OverlapKind::MirroredMultiHarness,
                    "Identical copy used by multiple harnesses. Consider Single Source of Truth (symlink or manifest) instead of deleting.".to_string(),
                    None,
                    Vec::new(),
                )
            } else {
                (
                    OverlapKind::MultiProjectCopy,
                    "Identical copy repeated across multiple projects. Consider promoting to a central catalog + skills.json/plugins.json.".to_string(),
                    None,
                    Vec::new(),
                )
            };

        let mut harnesses: Vec<String> = harnesses_set.into_iter().collect();
        harnesses.sort();

        groups.push(OverlapGroup {
            canonical_name: sorted[0].canonical_name.clone(),
            kind: kind.as_str().to_string(),
            overlap_kind,
            harnesses,
            paths: sorted.iter().map(|i| i.path.clone()).collect(),
            recommendation,
            unified_diff,
            diff_lines,
        });
    }

    groups.sort_by(|a, b| {
        let rank = |k: OverlapKind| match k {
            OverlapKind::DriftedMultiHarness => 0,
            OverlapKind::PrecedenceShadow => 1,
            OverlapKind::MirroredMultiHarness => 2,
            OverlapKind::MultiProjectCopy => 3,
            OverlapKind::SymlinkedMultiHarness => 4,
        };
        rank(a.overlap_kind)
            .cmp(&rank(b.overlap_kind))
            .then_with(|| a.canonical_name.cmp(&b.canonical_name))
    });

    let drifted_count = groups
        .iter()
        .filter(|g| g.overlap_kind == OverlapKind::DriftedMultiHarness)
        .count();
    let mirrored_count = groups
        .iter()
        .filter(|g| g.overlap_kind == OverlapKind::MirroredMultiHarness)
        .count();
    let shadow_count = groups
        .iter()
        .filter(|g| g.overlap_kind == OverlapKind::PrecedenceShadow)
        .count();
    let symlinked_count = groups
        .iter()
        .filter(|g| g.overlap_kind == OverlapKind::SymlinkedMultiHarness)
        .count();

    MultiHarnessReport {
        total_groups: groups.len(),
        drifted_count,
        mirrored_count,
        shadow_count,
        symlinked_count,
        groups,
    }
}

/// Safely toggles a plugin's `enabled` state in Antigravity's `config.json`.
/// Fails fast if an existing `config.json` contains invalid JSON (never silently wipes user config)
/// and writes atomically via a sibling `.tmp` file.
pub fn toggle_antigravity_plugin(
    config_json_path: &Path,
    plugin_dir_name: &str,
    enabled: bool,
) -> Result<()> {
    let mut root: Value = if config_json_path.exists() {
        let text = fs::read_to_string(config_json_path)
            .with_context(|| format!("Failed reading {}", config_json_path.display()))?;
        if text.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&text).with_context(|| {
                format!(
                    "Refusing to overwrite malformed JSON in {}",
                    config_json_path.display()
                )
            })?
        }
    } else {
        json!({})
    };

    let obj = root
        .as_object_mut()
        .context("Top-level config.json must be a JSON object")?;
    let plugins = obj
        .entry("plugins")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("`plugins` in config.json is not an object")?;

    let plugin = plugins.entry(plugin_dir_name.to_string()).or_insert_with(|| json!({}));
    plugin.as_object_mut().context("Plugin settings must be an object")?
        .insert("enabled".to_string(), json!(enabled));
    write_atomically(config_json_path, |file| {
        serde_json::to_writer_pretty(file, &root)?;
        Ok(())
    })
}

/// Synchronizes a drifted file from source to target through a sibling temporary file.
pub fn sync_drift_file(source: &Path, target: &Path) -> Result<()> {
    let mut source = fs::File::open(source)?;
    write_atomically(target, |file| {
        std::io::copy(&mut source, file)?;
        Ok(())
    })
}

fn write_atomically(path: &Path, write: impl FnOnce(&mut fs::File) -> Result<()>) -> Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let original = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Some(metadata),
        Ok(_) => anyhow::bail!("Destination must be a regular file"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    write(staged.as_file_mut())?;
    if let Some(metadata) = original {
        staged.as_file().set_permissions(metadata.permissions())?;
        staged.as_file().sync_all()?;
        staged.persist(path)?;
    } else {
        staged.as_file().sync_all()?;
        staged.persist_noclobber(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn computes_git_style_diff() {
        let dir = tempdir().unwrap();
        let a = dir.path().join("a.md");
        let b = dir.path().join("b.md");
        fs::write(&a, "line1\nold_line\nline3\n").unwrap();
        fs::write(&b, "line1\nnew_line\nline3\n").unwrap();

        let (unified, lines) =
            compute_file_diff(&a.to_string_lossy(), &b.to_string_lossy()).unwrap();
        assert!(unified.contains("-old_line"));
        assert!(unified.contains("+new_line"));
        assert!(lines.iter().any(|l| l.tag == "-" && l.text.contains("old_line")));
        assert!(lines.iter().any(|l| l.tag == "+" && l.text.contains("new_line")));
    }

    #[test]
    fn toggles_plugin_in_config_json() {
        let dir = tempdir().unwrap();
        let cfg = dir.path().join("config.json");
        toggle_antigravity_plugin(&cfg, "android-cli-plugin", false).unwrap();
        let text = fs::read_to_string(&cfg).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["plugins"]["android-cli-plugin"]["enabled"], json!(false));
    }
}
