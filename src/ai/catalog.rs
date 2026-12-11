//! Cross-platform AI harness, LLM, skill, rule, plugin, hook, MCP, memory, and model discovery.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, UNIX_EPOCH};

pub struct AiScanProgress {
    pub phase: Mutex<String>,
    pub scanned_dirs: AtomicU64,
    pub scanned_files: AtomicU64,
    pub artifacts_found: AtomicU64,
    started_at: Mutex<Option<Instant>>,
}

impl Default for AiScanProgress {
    fn default() -> Self {
        Self {
            phase: Mutex::new("IDLE".to_string()),
            scanned_dirs: AtomicU64::new(0),
            scanned_files: AtomicU64::new(0),
            artifacts_found: AtomicU64::new(0),
            started_at: Mutex::new(None),
        }
    }
}

impl AiScanProgress {
    pub fn reset(&self, phase: &str) {
        *self.phase.lock() = phase.to_string();
        self.scanned_dirs.store(0, Ordering::Relaxed);
        self.scanned_files.store(0, Ordering::Relaxed);
        self.artifacts_found.store(0, Ordering::Relaxed);
        *self.started_at.lock() = Some(Instant::now());
    }

    pub fn set_phase(&self, phase: &str) {
        *self.phase.lock() = phase.to_string();
    }

    pub fn elapsed_secs(&self) -> f64 {
        self.started_at
            .lock()
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AiHarness {
    Antigravity,
    Claude,
    Cursor,
    Windsurf,
    GitHubCopilot,
    VsCode,
    OpenAiCodex,
    Cline,
    RooCode,
    OpenCode,
    Aider,
    Hermes,
    Continue,
    Zed,
    JetBrainsJunie,
    AmazonQ,
    Kiro,
    Goose,
    Amp,
    Augment,
    Trae,
    PearAi,
    Tabnine,
    Qodo,
    Warp,
    Replit,
    FirebaseGenkit,
    Ollama,
    Vllm,
    LmStudio,
    LlamaCpp,
    LiteLlm,
    OpenWebUi,
    Jan,
    Gpt4All,
    LocalAi,
    ComfyUi,
    KoboldCpp,
    Tabby,
    OpenStandard,
    LocalModels,
}

impl AiHarness {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Antigravity => "Antigravity / Gemini",
            Self::Claude => "Claude Code / Desktop",
            Self::Cursor => "Cursor",
            Self::Windsurf => "Windsurf",
            Self::GitHubCopilot => "GitHub Copilot",
            Self::VsCode => "VS Code",
            Self::OpenAiCodex => "OpenAI Codex",
            Self::Cline => "Cline",
            Self::RooCode => "Roo Code",
            Self::OpenCode => "OpenCode",
            Self::Aider => "Aider",
            Self::Hermes => "Hermes Agent",
            Self::Continue => "Continue",
            Self::Zed => "Zed",
            Self::JetBrainsJunie => "JetBrains Junie",
            Self::AmazonQ => "Amazon Q",
            Self::Kiro => "Kiro",
            Self::Goose => "Goose",
            Self::Amp => "Amp",
            Self::Augment => "Augment",
            Self::Trae => "Trae",
            Self::PearAi => "PearAI",
            Self::Tabnine => "Tabnine",
            Self::Qodo => "Qodo",
            Self::Warp => "Warp",
            Self::Replit => "Replit",
            Self::FirebaseGenkit => "Firebase Genkit",
            Self::Ollama => "Ollama",
            Self::Vllm => "vLLM",
            Self::LmStudio => "LM Studio",
            Self::LlamaCpp => "llama.cpp",
            Self::LiteLlm => "LiteLLM Router",
            Self::OpenWebUi => "Open WebUI",
            Self::Jan => "Jan",
            Self::Gpt4All => "GPT4All",
            Self::LocalAi => "LocalAI",
            Self::ComfyUi => "ComfyUI",
            Self::KoboldCpp => "KoboldCPP",
            Self::Tabby => "Tabby",
            Self::OpenStandard => "Open Standard",
            Self::LocalModels => "Local Models / Cache",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AiArtifactKind {
    Rule,
    Skill,
    Plugin,
    McpConfig,
    Hook,
    Subagent,
    CommandOrWorkflow,
    MemoryOrKnowledge,
    Manifest,
    IgnoreFile,
    LocalModel,
}

impl AiArtifactKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rule => "Rule",
            Self::Skill => "Skill",
            Self::Plugin => "Plugin",
            Self::McpConfig => "MCP Config",
            Self::Hook => "Hook",
            Self::Subagent => "Subagent",
            Self::CommandOrWorkflow => "Command / Workflow",
            Self::MemoryOrKnowledge => "Memory / Knowledge",
            Self::Manifest => "Manifest",
            Self::IgnoreFile => "Ignore File",
            Self::LocalModel => "Local Model",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AiScope {
    Global,
    Project,
    Builtin,
    Unknown,
}

impl AiScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Project => "Project",
            Self::Builtin => "Built-in",
            Self::Unknown => "Other",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontmatterMeta {
    pub name: Option<String>,
    pub description: Option<String>,
    pub trigger: Option<String>,
    pub globs: Option<String>,
    pub always_apply: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiArtifact {
    pub path: String,
    pub canonical_name: String,
    pub harness: AiHarness,
    pub kind: AiArtifactKind,
    pub scope: AiScope,
    pub project_root: Option<String>,
    pub size_bytes: u64,
    pub mtime: u64,
    pub lines: usize,
    pub tokens_est: usize,
    pub blake3_hash: Option<String>,
    pub is_symlink: bool,
    pub symlink_target: Option<String>,
    pub enabled: Option<bool>,
    pub frontmatter: Option<FrontmatterMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiScanReport {
    pub mode: String, // "normal" or "deep"
    pub scanned_roots: Vec<String>,
    pub scan_seconds: f64,
    pub offer_deep_scan: bool,
    pub total_artifacts: usize,
    pub total_tokens_est: usize,
    pub total_bytes: u64,
    pub artifacts: Vec<AiArtifact>,
    pub by_harness: HashMap<String, usize>,
    pub by_kind: HashMap<String, usize>,
}

/// Returns cross-platform global directories where AI harnesses store configs, skills, plugins, and MCPs.
fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME").filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// Discover existing directories and configuration files.
pub fn discover_global_ai_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = codex_home() {
        if home.is_dir() { roots.push(home); }
    }

    if let Some(home) = dirs::home_dir() {
        for sub in [
            ".gemini",
            ".agents",
            ".agent",
            ".claude",
            ".cursor",
            ".codeium",
            ".codex",
            ".continue",
            ".hermes",
            ".opencode",
            ".warp",
            ".ollama",
            ".lmstudio",
            ".litellm",
            ".open-webui",
            ".localai",
            ".tabby",
            "jan",
            ".junie",
            ".amazonq",
            ".kiro",
            ".amp",
            ".augment",
            ".config",
        ] {
            let p = home.join(sub);
            if p.exists() && !roots.contains(&p) { roots.push(p); }
        }
        // Individual home dotfiles
        for file in [".claude.json", ".aider.conf.yml", ".goosehints"] {
            let p = home.join(file);
            if p.exists() {
                roots.push(p);
            }
        }
    }

    if let Some(cfg) = dirs::config_dir() {
        for sub in [
            "Claude",
            "Code/User",
            "Cursor/User",
            "Windsurf/User",
            "Zed",
            "devin",
            "goose",
            "opencode",
            "vllm",
            "jan",
            "LM Studio",
            "anythingllm-desktop",
        ] {
            let p = cfg.join(sub);
            if p.exists() {
                roots.push(p);
            }
        }
    }

    if let Some(local_data) = dirs::data_local_dir() {
        for sub in ["Claude", "Packages"] {
            let p = local_data.join(sub);
            if sub == "Packages" {
                // Only inspect Claude Windows Store package if present
                if let Ok(entries) = fs::read_dir(&p) {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().to_lowercase();
                        if name.starts_with("claude_") {
                            roots.push(entry.path());
                        }
                    }
                }
            } else if p.exists() {
                roots.push(p);
            }
        }
    }

    if let Some(cache) = dirs::cache_dir() {
        for sub in [
            "huggingface",
            "modelscope",
            "vllm",
            "llama.cpp",
            "lm-studio",
            "gpt4all",
            "mlx",
        ] {
            let p = cache.join(sub);
            if p.exists() {
                roots.push(p);
            }
        }
    }

    // Deduplicate
    let mut seen = HashSet::new();
    roots.retain(|p| seen.insert(p.clone()));
    roots
}

/// Returns OS-agnostic filesystem roots/volumes for Deep Scan.
pub fn discover_all_system_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut drives = Vec::new();
        for letter in b'A'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            if root.exists() {
                drives.push(root);
            }
        }
        drives
    }
    #[cfg(not(windows))]
    {
        let mut roots = vec![PathBuf::from("/")];
        if let Some(home) = dirs::home_dir() {
            if !roots.contains(&home) {
                roots.push(home);
            }
        }
        roots
    }
}

fn should_skip_dir_name(name_lower: &str, deep: bool) -> bool {
    matches!(
        name_lower,
        ".git"
            | "node_modules"
            | "target"
            | "__pycache__"
            | ".venv"
            | "venv"
            | "dist"
            | "build"
            | ".next"
            | ".nuxt"
            | ".cargo"
            | "windows"
            | "winsxs"
            | "$recycle.bin"
            | "system volume information"
            | "proc"
            | "sys"
            | "dev"
    ) || (deep && matches!(name_lower, "programdata" | "recovery"))
}

fn norm_lower(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

pub fn classify_ai_path(path: &Path) -> Option<(AiHarness, AiArtifactKind)> {
    let fname = path.file_name()?.to_string_lossy();
    let fname_lower = fname.to_lowercase();
    let full_lower = norm_lower(path);

    // 1. Exact filename matches (Open standards & well-known root files)
    match fname_lower.as_str() {
        "agents.md" | "agent.md" | "agents.override.md" => {
            return Some((AiHarness::OpenStandard, AiArtifactKind::Rule));
        }
        "llms.txt" | "llms-full.txt" => {
            return Some((AiHarness::OpenStandard, AiArtifactKind::MemoryOrKnowledge));
        }
        "soul.md" => return Some((AiHarness::Hermes, AiArtifactKind::Rule)),
        "claude.md" | "claude.local.md" => {
            return Some((AiHarness::Claude, AiArtifactKind::Rule));
        }
        "gemini.md" => return Some((AiHarness::Antigravity, AiArtifactKind::Rule)),
        ".cursorrules" => return Some((AiHarness::Cursor, AiArtifactKind::Rule)),
        ".cursorignore" => return Some((AiHarness::Cursor, AiArtifactKind::IgnoreFile)),
        ".windsurfrules" => return Some((AiHarness::Windsurf, AiArtifactKind::Rule)),
        ".clinerules" => return Some((AiHarness::Cline, AiArtifactKind::Rule)),
        ".roorules" | ".roomodes" => return Some((AiHarness::RooCode, AiArtifactKind::Rule)),
        "copilot-instructions.md" => {
            return Some((AiHarness::GitHubCopilot, AiArtifactKind::Rule));
        }
        "conventions.md" | ".aider.conf.yml" => {
            return Some((AiHarness::Aider, AiArtifactKind::Rule));
        }
        ".aiderignore" => return Some((AiHarness::Aider, AiArtifactKind::IgnoreFile)),
        "opencode.json" => return Some((AiHarness::OpenCode, AiArtifactKind::Manifest)),
        ".goosehints" => return Some((AiHarness::Goose, AiArtifactKind::Rule)),
        ".pearaiignore" => return Some((AiHarness::PearAi, AiArtifactKind::IgnoreFile)),
        ".tabnine.json" | "tabnine_config.json" => {
            return Some((AiHarness::Tabnine, AiArtifactKind::Manifest));
        }
        ".replit" => return Some((AiHarness::Replit, AiArtifactKind::Manifest)),
        "modelfile" => return Some((AiHarness::Ollama, AiArtifactKind::Manifest)),
        "vllm_config.yaml" | "vllm_config.yml" => {
            return Some((AiHarness::Vllm, AiArtifactKind::Manifest));
        }
        "litellm_config.yaml" | "litellm_config.yml" => {
            return Some((AiHarness::LiteLlm, AiArtifactKind::Manifest));
        }
        "localai.yaml" | "localai.yml" => {
            return Some((AiHarness::LocalAi, AiArtifactKind::Manifest));
        }
        "extra_model_paths.yaml" => {
            return Some((AiHarness::ComfyUi, AiArtifactKind::Manifest));
        }
        "jan.json" => return Some((AiHarness::Jan, AiArtifactKind::Manifest)),
        "memory.md" => return Some((AiHarness::Claude, AiArtifactKind::MemoryOrKnowledge)),
        "skill.md" => {
            let harness = infer_harness_from_path(&full_lower);
            return Some((harness, AiArtifactKind::Skill));
        }
        "plugin.json" | "gemini-extension.json" => {
            let harness = infer_harness_from_path(&full_lower);
            return Some((harness, AiArtifactKind::Plugin));
        }
        "plugins.json" | "skills.json" | "rules.json" => {
            if full_lower.contains("/.agents/")
                || full_lower.contains("/.agent/")
                || full_lower.contains("/.gemini/")
            {
                return Some((AiHarness::Antigravity, AiArtifactKind::Manifest));
            }
        }
        "hooks.json" => {
            if full_lower.contains("/.agents/")
                || full_lower.contains("/.gemini/")
                || full_lower.contains("/plugins/")
                || full_lower.contains("/.claude/")
            {
                let harness = infer_harness_from_path(&full_lower);
                return Some((harness, AiArtifactKind::Hook));
            }
        }
        "mcp_config.json" | "mcp.json" | ".mcp.json" | "claude_desktop_config.json"
        | "cline_mcp_settings.json" | "roo_mcp_settings.json" => {
            let harness = infer_harness_from_path(&full_lower);
            return Some((harness, AiArtifactKind::McpConfig));
        }
        ".claude.json" => return Some((AiHarness::Claude, AiArtifactKind::McpConfig)),
        _ => {}
    }

    // 2. Directory-context matches
    if full_lower.contains("/.cursor/rules/")
        && (fname_lower.ends_with(".mdc") || fname_lower.ends_with(".md"))
    {
        return Some((AiHarness::Cursor, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.cursor/commands/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Cursor, AiArtifactKind::CommandOrWorkflow));
    }
    if full_lower.contains("/.windsurf/rules/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Windsurf, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.windsurf/workflows/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Windsurf, AiArtifactKind::CommandOrWorkflow));
    }
    if full_lower.contains("/.codeium/windsurf/memories/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Windsurf, AiArtifactKind::MemoryOrKnowledge));
    }
    if full_lower.contains("/.claude/rules/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Claude, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.claude/agents/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Claude, AiArtifactKind::Subagent));
    }
    if full_lower.contains("/.claude/commands/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Claude, AiArtifactKind::CommandOrWorkflow));
    }
    if full_lower.contains("/.claude/hooks/") {
        return Some((AiHarness::Claude, AiArtifactKind::Hook));
    }
    if full_lower.contains("/.github/instructions/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::GitHubCopilot, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.github/prompts/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::GitHubCopilot, AiArtifactKind::CommandOrWorkflow));
    }
    if full_lower.contains("/.github/agents/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::GitHubCopilot, AiArtifactKind::Subagent));
    }
    if (full_lower.contains("/.gemini/config/rules/")
        || full_lower.contains("/.agents/rules/")
        || full_lower.contains("/.agent/rules/"))
        && fname_lower.ends_with(".md")
    {
        return Some((AiHarness::Antigravity, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.agents/workflows/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Antigravity, AiArtifactKind::CommandOrWorkflow));
    }
    if full_lower.contains("/.clinerules/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Cline, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.roo/rules/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::RooCode, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.hermes/") && (fname_lower == "config.yaml" || fname_lower == "config.yml") {
        return Some((AiHarness::Hermes, AiArtifactKind::McpConfig));
    }
    if (full_lower.contains("/.codex/") || codex_home().is_some_and(|home| path.starts_with(home)))
        && matches!(fname_lower.as_str(), "config.toml" | "instructions.md")
    {
        let kind = if fname_lower.ends_with(".md") {
            AiArtifactKind::Rule
        } else {
            AiArtifactKind::McpConfig
        };
        return Some((AiHarness::OpenAiCodex, kind));
    }
    if full_lower.contains("/.continue/rules/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Continue, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.continue/")
        && (fname_lower == "config.json" || fname_lower == "config.yaml" || full_lower.contains("/mcpservers/"))
    {
        return Some((AiHarness::Continue, AiArtifactKind::McpConfig));
    }
    if full_lower.contains("/zed/") && fname_lower == "settings.json" {
        return Some((AiHarness::Zed, AiArtifactKind::McpConfig));
    }
    if full_lower.contains("/.junie/") && (fname_lower == "guidelines.md" || fname_lower == "config.json") {
        let kind = if fname_lower.ends_with(".md") {
            AiArtifactKind::Rule
        } else {
            AiArtifactKind::Manifest
        };
        return Some((AiHarness::JetBrainsJunie, kind));
    }
    if full_lower.contains("/.amazonq/rules/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::AmazonQ, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.kiro/steering/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Kiro, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.augment/rules/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::Augment, AiArtifactKind::Rule));
    }
    if full_lower.contains("/.qodo/") && fname_lower == "config.toml" {
        return Some((AiHarness::Qodo, AiArtifactKind::Manifest));
    }
    if full_lower.contains("/.warp/workflows/") && (fname_lower.ends_with(".yaml") || fname_lower.ends_with(".yml")) {
        return Some((AiHarness::Warp, AiArtifactKind::CommandOrWorkflow));
    }
    if full_lower.contains("/memory-bank/") && fname_lower.ends_with(".md") {
        return Some((AiHarness::OpenStandard, AiArtifactKind::MemoryOrKnowledge));
    }
    if full_lower.contains("/.tabby/") && fname_lower == "config.toml" {
        return Some((AiHarness::Tabby, AiArtifactKind::Manifest));
    }
    if full_lower.contains("/.lmstudio/") && fname_lower.ends_with(".json") {
        return Some((AiHarness::LmStudio, AiArtifactKind::Manifest));
    }
    if full_lower.contains("/.ollama/") && fname_lower == "config.json" {
        return Some((AiHarness::Ollama, AiArtifactKind::Manifest));
    }
    if fname_lower.ends_with(".kcpps") {
        return Some((AiHarness::KoboldCpp, AiArtifactKind::Manifest));
    }
    if matches!(
        Path::new(&fname_lower).extension().and_then(|e| e.to_str()),
        Some("gguf" | "safetensors" | "onnx")
    ) {
        return Some((AiHarness::LocalModels, AiArtifactKind::LocalModel));
    }

    None
}

fn infer_harness_from_path(full_lower: &str) -> AiHarness {
    if full_lower.contains("/.gemini/")
        || full_lower.contains("/.antigravity-plugin/")
        || full_lower.contains("/.gemini-plugin/")
    {
        AiHarness::Antigravity
    } else if full_lower.contains("/.claude/")
        || full_lower.contains("/claude/")
        || full_lower.contains("claude_desktop_config")
        || full_lower.contains("/.claude-plugin/")
    {
        AiHarness::Claude
    } else if full_lower.contains("/.cursor/") {
        AiHarness::Cursor
    } else if full_lower.contains("/.windsurf/") || full_lower.contains("/windsurf/") {
        AiHarness::Windsurf
    } else if full_lower.contains("/.vscode/") || full_lower.contains("/code/user/") {
        if full_lower.contains("rooveterinaryinc.roo-cline") {
            AiHarness::RooCode
        } else if full_lower.contains("saoudrizwan.claude-dev") {
            AiHarness::Cline
        } else {
            AiHarness::VsCode
        }
    } else if full_lower.contains("/.roo/") || full_lower.contains("roo_mcp") {
        AiHarness::RooCode
    } else if full_lower.contains("cline_mcp") {
        AiHarness::Cline
    } else if full_lower.contains("/.junie/") {
        AiHarness::JetBrainsJunie
    } else if full_lower.contains("/.hermes/") {
        AiHarness::Hermes
    } else if full_lower.contains("/.continue/") {
        AiHarness::Continue
    } else {
        AiHarness::OpenStandard
    }
}

struct ScanEnv {
    global_markers: Vec<String>,
}

impl ScanEnv {
    fn detect() -> Self {
        let mut global_markers = Vec::new();
        if let Some(home) = codex_home() { global_markers.push(format!("{}/", norm_lower(&home))); }
        if let Some(home) = dirs::home_dir() {
            let home_l = norm_lower(&home);
            for sub in [
                ".gemini", ".claude", ".cursor", ".codeium", ".codex", ".continue", ".hermes",
                ".agents", ".warp", ".ollama", ".lmstudio", ".litellm", ".open-webui", ".localai",
                ".tabby",
            ] {
                global_markers.push(format!("{}/{}/", home_l, sub));
            }
        }
        if let Some(cfg) = dirs::config_dir() {
            global_markers.push(norm_lower(&cfg));
        }
        if let Some(local) = dirs::data_local_dir() {
            global_markers.push(norm_lower(&local));
        }
        Self { global_markers }
    }
}

fn infer_scope_and_project(path: &Path, env: &ScanEnv) -> (AiScope, Option<String>) {
    let full_lower = norm_lower(path);
    if full_lower.contains("/builtin/") {
        return (AiScope::Builtin, None);
    }
    if env.global_markers.iter().any(|m| full_lower.starts_with(m)) {
        return (AiScope::Global, None);
    }

    let mut cur = path.parent();
    while let Some(dir) = cur {
        if dir.join(".git").exists() {
            return (AiScope::Project, Some(dir.to_string_lossy().into_owned()));
        }
        cur = dir.parent();
    }

    (AiScope::Unknown, None)
}

pub fn parse_frontmatter(text: &str) -> Option<FrontmatterMeta> {
    let trimmed = text.trim_start_matches('\u{feff}');
    if !trimmed.starts_with("---") {
        return None;
    }
    let rest = &trimmed[3..];
    let end_idx = rest.find("\n---")?;
    let block = &rest[..end_idx];

    let mut meta = FrontmatterMeta {
        name: None,
        description: None,
        trigger: None,
        globs: None,
        always_apply: None,
    };

    let mut current_multiline_key: Option<String> = None;
    let mut multiline_buf = String::new();

    let flush_multiline = |key: &mut Option<String>, buf: &mut String, meta: &mut FrontmatterMeta| {
        if let Some(k) = key.take() {
            let val = buf.trim().to_string();
            buf.clear();
            if !val.is_empty() {
                match k.as_str() {
                    "name" => meta.name = Some(val),
                    "description" => meta.description = Some(val),
                    "trigger" => meta.trigger = Some(val),
                    "globs" => meta.globs = Some(val),
                    _ => {}
                }
            }
        }
    };

    for line in block.lines() {
        let is_indented = line.starts_with(' ') || line.starts_with('\t');
        if is_indented && current_multiline_key.is_some() {
            if !multiline_buf.is_empty() {
                multiline_buf.push(' ');
            }
            multiline_buf.push_str(line.trim());
            continue;
        }
        flush_multiline(&mut current_multiline_key, &mut multiline_buf, &mut meta);

        let l = line.trim();
        if let Some((k, v)) = l.split_once(':') {
            let key = k.trim().to_lowercase();
            let raw_val = v.trim();
            if raw_val.is_empty()
                || raw_val == ">"
                || raw_val == ">-"
                || raw_val == "|"
                || raw_val == "|-"
            {
                current_multiline_key = Some(key);
                multiline_buf.clear();
                continue;
            }
            let val = raw_val.trim_matches('"').trim_matches('\'').to_string();
            match key.as_str() {
                "name" => meta.name = Some(val),
                "description" => meta.description = Some(val),
                "trigger" => meta.trigger = Some(val),
                "globs" => meta.globs = Some(val),
                "alwaysapply" | "always_apply" => {
                    meta.always_apply = Some(val.eq_ignore_ascii_case("true"));
                }
                _ => {}
            }
        }
    }
    flush_multiline(&mut current_multiline_key, &mut multiline_buf, &mut meta);
    Some(meta)
}

fn canonical_name_for(path: &Path, kind: AiArtifactKind, fm: Option<&FrontmatterMeta>) -> String {
    if let Some(meta) = fm {
        if let Some(n) = &meta.name {
            if !n.is_empty() {
                return n.clone();
            }
        }
    }
    if matches!(kind, AiArtifactKind::Skill | AiArtifactKind::Plugin) {
        if let Some(parent_name) = path.parent().and_then(|p| p.file_name()) {
            return parent_name.to_string_lossy().into_owned();
        }
    }
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

#[cfg(windows)]
fn is_cloud_only_placeholder(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    let attrs = meta.file_attributes();
    (attrs
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS))
        != 0
}

#[cfg(not(windows))]
fn is_cloud_only_placeholder(_meta: &fs::Metadata) -> bool {
    false
}

fn inspect_artifact(
    path: &Path,
    harness: AiHarness,
    kind: AiArtifactKind,
    env: &ScanEnv,
) -> Option<AiArtifact> {
    let sym_meta = fs::symlink_metadata(path).ok()?;
    let is_symlink = sym_meta.file_type().is_symlink();
    let symlink_target = if is_symlink {
        fs::read_link(path).ok().map(|p| p.to_string_lossy().into_owned())
    } else {
        None
    };

    let meta = fs::metadata(path).unwrap_or(sym_meta);
    let size_bytes = meta.len();
    let cloud_only = is_cloud_only_placeholder(&meta);
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let (scope, project_root) = infer_scope_and_project(path, env);

    let (lines, tokens_est, blake3_hash, frontmatter) =
        if cloud_only || kind == AiArtifactKind::LocalModel || size_bytes > 4 * 1024 * 1024 {
            (0, 0, None, None)
        } else if let Ok(bytes) = fs::read(path) {
            let hash = blake3::hash(&bytes).to_hex().to_string();
            let text = String::from_utf8_lossy(&bytes);
            let line_count = text.lines().count();
            let tokens = text.chars().count().div_ceil(4);
            let fm = parse_frontmatter(&text);
            (line_count, tokens, Some(hash), fm)
        } else {
            (0, 0, None, None)
        };

    let canonical_name = canonical_name_for(path, kind, frontmatter.as_ref());

    Some(AiArtifact {
        path: path.to_string_lossy().into_owned(),
        canonical_name,
        harness,
        kind,
        scope,
        project_root,
        size_bytes,
        mtime,
        lines,
        tokens_est,
        blake3_hash,
        is_symlink,
        symlink_target,
        enabled: None,
        frontmatter,
    })
}

fn walk_dir_for_ai(
    root: &Path,
    deep: bool,
    max_depth: usize,
    env: &ScanEnv,
    visited_dirs: &mut HashSet<PathBuf>,
    progress: Option<&AiScanProgress>,
    out: &mut Vec<AiArtifact>,
) {
    if root.is_file() {
        if let Some(p) = progress {
            p.scanned_files.fetch_add(1, Ordering::Relaxed);
        }
        if let Some((h, k)) = classify_ai_path(root) {
            if let Some(a) = inspect_artifact(root, h, k, env) {
                if let Some(p) = progress {
                    p.artifacts_found.fetch_add(1, Ordering::Relaxed);
                }
                out.push(a);
            }
        }
        return;
    }

    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > max_depth || !visited_dirs.insert(dir.clone()) {
            continue;
        }
        if let Some(p) = progress {
            p.scanned_dirs.fetch_add(1, Ordering::Relaxed);
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let name_lower = entry.file_name().to_string_lossy().to_lowercase();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() && !ft.is_symlink() {
                if !should_skip_dir_name(&name_lower, deep) {
                    stack.push((p, depth + 1));
                }
            } else if ft.is_file() || ft.is_symlink() {
                if let Some(prog) = progress {
                    prog.scanned_files.fetch_add(1, Ordering::Relaxed);
                }
                if let Some((h, k)) = classify_ai_path(&p) {
                    if let Some(a) = inspect_artifact(&p, h, k, env) {
                        if let Some(prog) = progress {
                            prog.artifacts_found.fetch_add(1, Ordering::Relaxed);
                        }
                        out.push(a);
                    }
                }
            }
        }
    }
}

pub fn scan_ai_normal_with_progress(
    extra_roots: &[PathBuf],
    progress: Option<&AiScanProgress>,
) -> AiScanReport {
    let t0 = Instant::now();
    if let Some(p) = progress {
        p.reset("SCANNING (NORMAL)");
    }
    let env = ScanEnv::detect();
    let mut roots = discover_global_ai_roots();
    for r in extra_roots {
        if r.exists() && !roots.contains(r) {
            roots.push(r.clone());
        }
    }
    let mut visited_dirs = HashSet::new();
    let mut artifacts = Vec::new();
    for r in &roots {
        walk_dir_for_ai(r, false, 10, &env, &mut visited_dirs, progress, &mut artifacts);
    }
    build_ai_report("normal", &roots, artifacts, t0.elapsed().as_secs_f64(), true)
}

pub fn scan_ai_deep_with_progress(
    custom_roots: &[PathBuf],
    progress: Option<&AiScanProgress>,
) -> AiScanReport {
    let t0 = Instant::now();
    if let Some(p) = progress {
        p.reset("DEEP SCANNING DRIVES");
    }
    let env = ScanEnv::detect();
    let roots = if custom_roots.is_empty() {
        discover_all_system_roots()
    } else {
        custom_roots.to_vec()
    };
    let mut visited_dirs = HashSet::new();
    let mut artifacts = Vec::new();
    for r in &roots {
        walk_dir_for_ai(r, true, 16, &env, &mut visited_dirs, progress, &mut artifacts);
    }
    build_ai_report("deep", &roots, artifacts, t0.elapsed().as_secs_f64(), false)
}

fn build_ai_report(
    mode: &str,
    roots: &[PathBuf],
    mut artifacts: Vec<AiArtifact>,
    scan_seconds: f64,
    offer_deep_scan: bool,
) -> AiScanReport {
    // Deduplicate by exact path
    let mut seen = HashSet::new();
    artifacts.retain(|a| seen.insert(a.path.clone()));

    let mut by_harness: HashMap<String, usize> = HashMap::new();
    let mut by_kind: HashMap<String, usize> = HashMap::new();
    let mut total_tokens_est = 0usize;
    let mut total_bytes = 0u64;

    for a in &artifacts {
        *by_harness.entry(a.harness.as_str().to_string()).or_default() += 1;
        *by_kind.entry(a.kind.as_str().to_string()).or_default() += 1;
        total_tokens_est += a.tokens_est;
        total_bytes += a.size_bytes;
    }

    AiScanReport {
        mode: mode.to_string(),
        scanned_roots: roots
            .iter()
            .map(|r| r.to_string_lossy().into_owned())
            .collect(),
        scan_seconds,
        offer_deep_scan,
        total_artifacts: artifacts.len(),
        total_tokens_est,
        total_bytes,
        artifacts,
        by_harness,
        by_kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_major_harnesses() {
        assert_eq!(
            classify_ai_path(Path::new("/repo/CLAUDE.md")),
            Some((AiHarness::Claude, AiArtifactKind::Rule))
        );
        assert_eq!(
            classify_ai_path(Path::new("/repo/AGENTS.md")),
            Some((AiHarness::OpenStandard, AiArtifactKind::Rule))
        );
        assert_eq!(
            classify_ai_path(Path::new("/repo/.vscode/mcp.json")),
            Some((AiHarness::VsCode, AiArtifactKind::McpConfig))
        );
        assert_eq!(
            classify_ai_path(Path::new("/home/u/.hermes/config.yaml")),
            Some((AiHarness::Hermes, AiArtifactKind::McpConfig))
        );
        assert_eq!(
            classify_ai_path(Path::new("/home/u/SOUL.md")),
            Some((AiHarness::Hermes, AiArtifactKind::Rule))
        );
    }

    #[test]
    fn parses_yaml_frontmatter() {
        let md = "---\nname: my-skill\ndescription: Does X\ntrigger: model_decision\n---\n# Body";
        let fm = parse_frontmatter(md).unwrap();
        assert_eq!(fm.name.as_deref(), Some("my-skill"));
        assert_eq!(fm.description.as_deref(), Some("Does X"));
        assert_eq!(fm.trigger.as_deref(), Some("model_decision"));
    }
}
