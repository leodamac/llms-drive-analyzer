//! Config Doctor / Spec Linter for AI agents, harnesses, plugins, skills, rules, and MCPs.

use super::catalog::{AiArtifact, AiArtifactKind, AiHarness, AiScope};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;

pub const RULE_MCP_HARDCODED_SECRET: &str = "MCP001-HARDCODED-SECRET";
pub const RULE_MCP_YAML_NO_SERVERS: &str = "MCP002-YAML-NO-SERVERS";
pub const RULE_MCP_INVALID_JSON: &str = "MCP003-INVALID-JSON";
pub const RULE_MCP_VSCODE_WRONG_KEY: &str = "MCP004-VSCODE-WRONG-KEY";
pub const RULE_MCP_ZED_WRONG_KEY: &str = "MCP005-ZED-WRONG-KEY";
pub const RULE_MCP_MISSING_TRANSPORT: &str = "MCP006-MISSING-TRANSPORT";
const RULE_MCP_INVALID_TOML: &str = "MCP011-INVALID-TOML";
pub const RULE_MCP_LEGACY_SSE: &str = "MCP008-LEGACY-SSE";
pub const RULE_MCP_BROKEN_COMMAND: &str = "MCP009-BROKEN-COMMAND-PATH";
pub const RULE_SKILL_MISSING_FM: &str = "SKILL001-MISSING-FRONTMATTER";
pub const RULE_SKILL_MISSING_DESC: &str = "SKILL003-MISSING-DESCRIPTION";
pub const RULE_LEGACY_CURSORRULES: &str = "RULE001-LEGACY-CURSORRULES";
pub const RULE_COPILOT_WRONG_DIR: &str = "RULE003-COPILOT-WRONG-DIR";
pub const RULE_PLUG_MISPLACED_HOOKS: &str = "PLUG002-MISPLACED-HOOKS";
pub const RULE_PROMPT_ALLCAPS_BOOSTERS: &str = "PROMPT001-ALLCAPS-BOOSTERS";
pub const RULE_PROMPT_VERIFICATION_RITUAL: &str = "PROMPT002-VERIFICATION-RITUAL";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiagSeverity {
    Error,
    Warning,
    Info,
}

impl DiagSeverity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warning => "WARN",
            Self::Info => "INFO",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigDiagnostic {
    pub severity: DiagSeverity,
    pub rule_id: String,
    pub harness: String,
    pub path: String,
    pub message: String,
    pub suggested_fix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorReport {
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
    pub diagnostics: Vec<ConfigDiagnostic>,
}

pub fn run_doctor(artifacts: &[AiArtifact]) -> DoctorReport {
    let mut diags = Vec::new();
    for a in artifacts {
        match a.kind {
            AiArtifactKind::McpConfig => validate_mcp_config(a, &mut diags),
            AiArtifactKind::Skill => validate_skill(a, &mut diags),
            AiArtifactKind::Rule => validate_rule(a, &mut diags),
            AiArtifactKind::Plugin => validate_plugin(a, &mut diags),
            AiArtifactKind::Manifest => validate_manifest(a, &mut diags),
            AiArtifactKind::Hook => validate_hook(a, &mut diags),
            _ => {}
        }
    }

    let errors = diags.iter().filter(|d| d.severity == DiagSeverity::Error).count();
    let warnings = diags.iter().filter(|d| d.severity == DiagSeverity::Warning).count();
    let infos = diags.iter().filter(|d| d.severity == DiagSeverity::Info).count();

    DoctorReport {
        errors,
        warnings,
        infos,
        diagnostics: diags,
    }
}

fn push_diag(
    out: &mut Vec<ConfigDiagnostic>,
    severity: DiagSeverity,
    rule_id: &str,
    a: &AiArtifact,
    message: impl Into<String>,
    suggested_fix: impl Into<String>,
) {
    out.push(ConfigDiagnostic {
        severity,
        rule_id: rule_id.to_string(),
        harness: a.harness.as_str().to_string(),
        path: a.path.clone(),
        message: message.into(),
        suggested_fix: suggested_fix.into(),
    });
}

fn looks_like_hardcoded_secret(text: &str) -> bool {
    let markers = [
        "sk-ant-", "sk-proj-", "sk-live-", "ghp_", "github_pat_", "AIzaSy", "xoxb-", "xoxp-",
    ];
    markers.iter().any(|m| text.contains(m))
}

fn validate_mcp_config(a: &AiArtifact, out: &mut Vec<ConfigDiagnostic>) {
    let p = Path::new(&a.path);
    let Ok(text) = fs::read_to_string(p) else {
        return;
    };

    if a.scope == AiScope::Project && looks_like_hardcoded_secret(&text) {
        push_diag(
            out,
            DiagSeverity::Error,
            RULE_MCP_HARDCODED_SECRET,
            a,
            "Possible hardcoded API key/token detected inside a project-scoped MCP config.",
            "Move secrets to environment variables or user-level global config and rotate the key.",
        );
    }

    if a.harness == AiHarness::OpenAiCodex && p.extension().is_some_and(|e| e == "toml") {
        let Ok(document) = text.trim_start_matches('\u{feff}').parse::<toml_edit::DocumentMut>() else {
            push_diag(out, DiagSeverity::Error, RULE_MCP_INVALID_TOML, a,
                "Invalid Codex TOML configuration.", "Correct the TOML syntax in Codex config.toml.");
            return;
        };
        if let Some(servers) = document.get("mcp_servers") {
            if let Some(table) = servers.as_table_like() {
                for (name, config) in table.iter() {
                    let config = config.as_table_like();
                    let field = |key| config.and_then(|t| t.get(key)).and_then(toml_edit::Item::as_str);
                    validate_transport(a, out, name, field("command"), field("url"));
                }
            } else {
                push_diag(out, DiagSeverity::Error, RULE_MCP_INVALID_TOML, a,
                    "Codex mcp_servers must be a table.", "Declare each server as an mcp_servers entry.");
            }
        }
        return;
    }

    if a.path.to_lowercase().ends_with(".yaml") || a.path.to_lowercase().ends_with(".yml") {
        // Basic YAML check for Hermes / Continue / Trae
        if !text.contains("mcp_servers") && !text.contains("mcpServers") {
            push_diag(
                out,
                DiagSeverity::Info,
                RULE_MCP_YAML_NO_SERVERS,
                a,
                "YAML config does not declare an `mcp_servers` or `mcpServers` block.",
                "Add `mcp_servers:` if you intend to expose MCP tools from this file.",
            );
        }
        return;
    }

    let text = text.trim_start_matches('\u{feff}');
    let parsed = if matches!(a.harness, AiHarness::VsCode | AiHarness::Zed) {
        normalize_jsonc(text).and_then(|bytes| serde_json::from_slice(&bytes).ok())
    } else {
        serde_json::from_str(text).ok()
    };
    let val: Value = match parsed {
        Some(v) => v,
        None => {
            push_diag(
                out,
                DiagSeverity::Error,
                RULE_MCP_INVALID_JSON,
                a,
                "Invalid configuration syntax.",
                "Fix JSON syntax (check trailing commas or unquoted keys).",
            );
            return;
        }
    };

    // Harness-specific root key validation
    match a.harness {
        AiHarness::VsCode => {
            if val.get("servers").is_none() && val.get("mcpServers").is_some() {
                push_diag(
                    out,
                    DiagSeverity::Error,
                    RULE_MCP_VSCODE_WRONG_KEY,
                    a,
                    "VS Code `mcp.json` uses `\"servers\"`, not `\"mcpServers\"`.",
                    "Rename top-level key `\"mcpServers\"` to `\"servers\"`.",
                );
            }
        }
        AiHarness::Zed
            if val.get("context_servers").is_none() && val.get("mcpServers").is_some() =>
        {
            push_diag(
                out,
                DiagSeverity::Error,
                RULE_MCP_ZED_WRONG_KEY,
                a,
                "Zed `settings.json` uses `\"context_servers\"`, not `\"mcpServers\"`.",
                "Rename `\"mcpServers\"` to `\"context_servers\"`.",
            );
        }
        _ => {}
    }

    let servers_obj = val
        .get("mcpServers")
        .or_else(|| val.get("servers"))
        .or_else(|| val.get("context_servers"))
        .and_then(|v| v.as_object());

    if let Some(servers) = servers_obj {
        for (name, cfg) in servers {
            let command = cfg.get("command").and_then(|cmd| {
                cmd.as_str().or_else(|| {
                    if a.harness == AiHarness::Zed { cmd.get("path").and_then(Value::as_str) } else { None }
                })
            });
            let url = cfg.get("url").or_else(|| cfg.get("serverUrl")).and_then(Value::as_str);
            if a.harness == AiHarness::Antigravity && (cfg.get("sseUrl").is_some() || cfg.get("httpUrl").is_some()) {
                push_diag(out, DiagSeverity::Error, RULE_MCP_LEGACY_SSE, a,
                    format!("Server `{name}` uses a retired remote transport field."),
                    "Use serverUrl for a Streamable HTTP endpoint.");
            }
            validate_transport(a, out, name, command, url);
        }
    }
}

// VS Code and Zed accept JSON with comments and trailing commas.
fn normalize_jsonc(text: &str) -> Option<Vec<u8>> {
    let mut bytes = text.as_bytes().iter().copied().peekable();
    let mut output = Vec::with_capacity(text.len());
    let mut string = false;
    let mut trailing = None;
    while let Some(byte) = bytes.next() {
        if string {
            output.push(byte);
            if byte == b'\\' {
                output.push(bytes.next()?);
            } else if byte == b'"' {
                string = false;
            }
            continue;
        }
        match (byte, bytes.peek()) {
            (b'/', Some(b'/')) => {
                output.push(b' ');
                for b in bytes.by_ref() {
                    if b == b'\n' { break; }
                }
            }
            (b'/', Some(b'*')) => {
                bytes.next();
                loop {
                    if bytes.next()? == b'*' && bytes.peek() == Some(&b'/') {
                        bytes.next();
                        break;
                    }
                }
                output.push(b' ');
            }
            (b, _) if b.is_ascii_whitespace() => output.push(b),
            (b, _) => {
                if matches!(b, b'}' | b']') {
                    if let Some(index) = trailing {
                        output[index] = b' ';
                    }
                }
                trailing = (b == b',' && output.iter().rev().find(|c| !c.is_ascii_whitespace())
                    .is_some_and(|c| !matches!(c, b'{' | b'[' | b',' | b':'))).then_some(output.len());
                string = b == b'"';
                output.push(b);
            }
        }
    }
    Some(output)
}

fn validate_transport(a: &AiArtifact, out: &mut Vec<ConfigDiagnostic>, name: &str, command: Option<&str>, url: Option<&str>) {
    let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    let command = command.filter(|s| !s.trim().is_empty());
    if command.is_none() && url.is_none_or(|s| s.trim().is_empty()) {
        push_diag(out, DiagSeverity::Error, RULE_MCP_MISSING_TRANSPORT, a,
            format!("Server `{name}` has neither a command nor a remote URL."),
            "Define a local command with optional arguments, or a supported remote endpoint.");
    }
    if let Some(cmd) = command {
        let is_literal = !cmd.contains('$') && !cmd.contains('%') && !cmd.starts_with('~');
        if is_literal && Path::new(cmd).is_absolute() && !Path::new(cmd).is_file() {
            push_diag(out, DiagSeverity::Error, RULE_MCP_BROKEN_COMMAND, a,
                format!("Server `{name}` has an executable path that does not exist."),
                "Update command to a valid executable path or a binary on PATH.");
        }
    }
}

fn validate_skill(a: &AiArtifact, out: &mut Vec<ConfigDiagnostic>) {
    match &a.frontmatter {
        None => push_diag(
            out,
            DiagSeverity::Error,
            RULE_SKILL_MISSING_FM,
            a,
            "SKILL.md is missing YAML frontmatter (`--- ... ---`).",
            "Add YAML frontmatter with `name` and `description` for progressive disclosure.",
        ),
        Some(fm) => {
            if fm.name.as_deref().unwrap_or("").is_empty() {
                push_diag(
                    out,
                    DiagSeverity::Warning,
                    "SKILL002-MISSING-NAME",
                    a,
                    "SKILL.md frontmatter is missing `name`.",
                    "Add `name: <skill-id>` to frontmatter.",
                );
            }
            if fm.description.as_deref().unwrap_or("").is_empty() {
                push_diag(
                    out,
                    DiagSeverity::Error,
                    RULE_SKILL_MISSING_DESC,
                    a,
                    "SKILL.md frontmatter is missing `description` (agents won't know when to activate it).",
                    "Add a concise `description:` explaining when to trigger this skill.",
                );
            }
        }
    }

    if a.lines > 500 {
        push_diag(
            out,
            DiagSeverity::Warning,
            "SKILL004-OVERSIZED",
            a,
            format!(
                "SKILL.md has {} lines (~{} tokens), exceeding the 500-line Agent Skills guideline (dilutes attention when activated).",
                a.lines, a.tokens_est
            ),
            "Move dense reference tables/specs into `references/*.md` (1 level deep) and link them from SKILL.md (Progressive Disclosure Level 3).",
        );
    }
}

fn validate_rule(a: &AiArtifact, out: &mut Vec<ConfigDiagnostic>) {
    let fname = Path::new(&a.path)
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let full_lower = a.path.replace('\\', "/").to_lowercase();

    if fname == ".cursorrules" {
        push_diag(
            out,
            DiagSeverity::Warning,
            RULE_LEGACY_CURSORRULES,
            a,
            "Legacy `.cursorrules` file detected.",
            "Migrate to `.cursor/rules/*.mdc` with `description`, `globs`, and `alwaysApply` frontmatter.",
        );
    }
    if fname == ".windsurfrules" {
        push_diag(
            out,
            DiagSeverity::Warning,
            "RULE002-LEGACY-WINDSURFRULES",
            a,
            "Legacy `.windsurfrules` file detected.",
            "Migrate to `.windsurf/rules/*.md`.",
        );
    }
    if fname == "copilot-instructions.md" && !full_lower.contains("/.github/") {
        push_diag(
            out,
            DiagSeverity::Error,
            RULE_COPILOT_WRONG_DIR,
            a,
            "`copilot-instructions.md` is outside `.github/` and will be ignored by GitHub Copilot.",
            "Move it to `.github/copilot-instructions.md`.",
        );
    }

    if a.harness == AiHarness::Antigravity {
        if let Some(fm) = &a.frontmatter {
            if let Some(trig) = &fm.trigger {
                if !matches!(
                    trig.as_str(),
                    "always_on" | "model_decision" | "glob" | "manual"
                ) {
                    push_diag(
                        out,
                        DiagSeverity::Error,
                        "RULE004-INVALID-TRIGGER",
                        a,
                        format!("Invalid Antigravity rule trigger `{}`.", trig),
                        "Use one of: `always_on`, `model_decision`, `glob`, or `manual`.",
                    );
                }
            }
        }
    }

    if a.tokens_est > 4000 {
        push_diag(
            out,
            DiagSeverity::Warning,
            "RULE005-CONTEXT-BLOAT",
            a,
            format!("Rule file is large (~{} tokens) and may cause context bloat.", a.tokens_est),
            "Trim to concise, checkable directives or convert to on-demand skill.",
        );
    }

    // Model-agnostic advisory prompt hygiene checks (INFO only: smaller/local models may still benefit from explicit scaffolding)
    if let Ok(text) = fs::read_to_string(&a.path) {
        let booster_hits = ["CRITICAL:", "IMPORTANT:", "MUST ALWAYS", "NEVER EVER", "DO NOT EVER"]
            .iter()
            .map(|m| text.matches(m).count())
            .sum::<usize>();
        if booster_hits >= 4 {
            push_diag(
                out,
                DiagSeverity::Info,
                RULE_PROMPT_ALLCAPS_BOOSTERS,
                a,
                format!(
                    "Found {} ALL-CAPS prompt boosters (e.g. CRITICAL/IMPORTANT/MUST ALWAYS).",
                    booster_hits
                ),
                "On frontier models, heavy ALL-CAPS emphasis often adds token overhead without accuracy gain; prefer calm, specific rules explaining why/when (keep explicit guardrails if targeting smaller local models).",
            );
        }
        let lower = text.to_lowercase();
        if lower.contains("double-check every") || lower.contains("verify twice") {
            push_diag(
                out,
                DiagSeverity::Info,
                RULE_PROMPT_VERIFICATION_RITUAL,
                a,
                "Rule contains redundant verification ritual phrasing ('double-check every' / 'verify twice').",
                "Prefer deterministic tool checks (tests, linters) over repeated LLM self-verification prompts.",
            );
        }
    }
}

fn validate_plugin(a: &AiArtifact, out: &mut Vec<ConfigDiagnostic>) {
    let p = Path::new(&a.path);
    if let Ok(text) = fs::read_to_string(p) {
        if let Err(e) = serde_json::from_str::<Value>(&text) {
            push_diag(
                out,
                DiagSeverity::Error,
                "PLUG001-INVALID-JSON",
                a,
                format!("Invalid plugin manifest JSON: {}", e),
                "Fix JSON syntax in plugin.json.",
            );
        }
    }

    let fname = p
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if a.harness == AiHarness::Antigravity && fname == "plugin.json" {
        if let Some(plugin_dir) = p.parent() {
            if plugin_dir.join("hooks").join("hooks.json").exists()
                && !plugin_dir.join("hooks.json").exists()
            {
                push_diag(
                    out,
                    DiagSeverity::Error,
                    RULE_PLUG_MISPLACED_HOOKS,
                    a,
                    "Native Antigravity plugin has `hooks/hooks.json` instead of root `hooks.json`.",
                    "Move `hooks/hooks.json` directly to `<plugin_dir>/hooks.json`.",
                );
            }
        }
    }
}

fn validate_manifest(a: &AiArtifact, out: &mut Vec<ConfigDiagnostic>) {
    let fname = Path::new(&a.path)
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if fname != "skills.json" && fname != "plugins.json" {
        return;
    }
    let Ok(text) = fs::read_to_string(&a.path) else {
        return;
    };
    let val: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            push_diag(
                out,
                DiagSeverity::Error,
                "MAN001-INVALID-JSON",
                a,
                format!("Invalid JSON in {}: {}", fname, e),
                "Fix JSON syntax.",
            );
            return;
        }
    };

    if let Some(entries) = val.get("entries").and_then(|v| v.as_array()) {
        for entry in entries {
            if let Some(inc) = entry.get("include_only").and_then(|v| v.as_array()) {
                for item in inc.iter().filter_map(|v| v.as_str()) {
                    if item.starts_with('/') || item.contains("..") {
                        push_diag(
                            out,
                            DiagSeverity::Error,
                            "MAN002-INVALID-INCLUDE-ONLY",
                            a,
                            format!("Invalid `include_only` entry `{}` (leading `/` or `..` is ignored).", item),
                            "Use a literal item name or relative subpath without leading `/` or `..`.",
                        );
                    }
                }
            }
        }
    }
}

fn validate_hook(a: &AiArtifact, out: &mut Vec<ConfigDiagnostic>) {
    if a.path.to_lowercase().ends_with(".json") {
        if let Ok(text) = fs::read_to_string(&a.path) {
            if let Err(e) = serde_json::from_str::<Value>(&text) {
                push_diag(
                    out,
                    DiagSeverity::Error,
                    "HOOK001-INVALID-JSON",
                    a,
                    format!("Invalid hooks.json syntax: {}", e),
                    "Fix JSON syntax in hooks.json.",
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::catalog::AiScope;
    use tempfile::tempdir;

    #[test]
    fn detects_vscode_wrong_mcp_key() {
        let dir = tempdir().unwrap();
        let mcp_path = dir.path().join("mcp.json");
        fs::write(&mcp_path, r#"{"mcpServers": {"test": {"command": "node"}}}"#).unwrap();
        let artifact = AiArtifact {
            path: mcp_path.to_string_lossy().into_owned(),
            canonical_name: "mcp.json".into(),
            harness: AiHarness::VsCode,
            kind: AiArtifactKind::McpConfig,
            scope: AiScope::Project,
            project_root: None,
            size_bytes: 50,
            mtime: 0,
            lines: 1,
            tokens_est: 12,
            blake3_hash: None,
            is_symlink: false,
            symlink_target: None,
            enabled: None,
            frontmatter: None,
        };
        let report = run_doctor(&[artifact]);
        assert_eq!(report.errors, 1);
        assert_eq!(report.diagnostics[0].rule_id, RULE_MCP_VSCODE_WRONG_KEY);
    }
    #[test]
    fn validates_installed_client_formats() {
        let dir = tempdir().unwrap();
        for (name, harness, content, expected) in [
            ("config.toml", AiHarness::OpenAiCodex, "[mcp_servers.demo]\ncommand = 'node'\n", None),
            ("config.toml", AiHarness::OpenAiCodex, "[mcp_servers.demo]\nargs = []\n", Some(RULE_MCP_MISSING_TRANSPORT)),
            ("config.toml", AiHarness::OpenAiCodex, "[mcp_servers", Some(RULE_MCP_INVALID_TOML)),
            ("mcp_config.json", AiHarness::Antigravity, r#"{"mcpServers":{"demo":{"serverUrl":"https://example.test/mcp"}}}"#, None),
            ("mcp.json", AiHarness::VsCode, r#"{/* comment */"servers":{"demo":{"url":"https://example.test/mcp",},},}"#, None),
            ("settings.json", AiHarness::Zed, r#"{"context_servers":{"demo":{"command":{"path":"node","args":[]}}}}"#, None),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, content).unwrap();
            let artifact: AiArtifact = serde_json::from_value(serde_json::json!({
                "path": path, "canonical_name": name, "harness": harness, "kind": AiArtifactKind::McpConfig,
                "scope": AiScope::Global, "size_bytes": content.len(), "mtime": 0, "lines": 1,
                "tokens_est": 1, "is_symlink": false
            })).unwrap();
            let findings = run_doctor(&[artifact]);
            assert_eq!(findings.diagnostics.first().map(|d| d.rule_id.as_str()), expected);
        }
    }

}
