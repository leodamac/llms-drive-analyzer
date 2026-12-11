# LLMs Drive Analyzer (`llms-drive-analyzer`)

Cross-platform AI ecosystem, local LLM runtime/router, MCP, skill, rule & plugin analyzer, Config Doctor, multi-harness drift diff tool, and hardware capacity profiler built in Rust.

## Features

- **Cross-Platform AI Ecosystem Scanner (Normal + Deep Scan):**
  - Discovers rules, skills (`SKILL.md`), plugins, hooks, subagents, workflows, MCP configs, memory banks, and local models across 40+ harnesses, IDEs, CLIs, and local LLM runtimes/routers (Antigravity, Claude, Cursor, Windsurf, Copilot, VS Code, Codex, Cline, Roo Code, OpenCode, Aider, Hermes, Continue, Zed, Junie, Amazon Q, Kiro, Goose, Amp, Augment, Trae, PearAI, Tabnine, Qodo, Warp, Ollama, vLLM, LM Studio, llama.cpp, LiteLLM, Open WebUI, Jan, GPT4All, LocalAI, ComfyUI, KoboldCPP, Tabby).
  - **Normal Scan** inspects standard global paths + project roots, then offers **Deep Scan** across all drives/volumes for non-standard installations.
- **Config Doctor / Spec Linter:**
  - Validates MCP root keys (`mcpServers` vs `servers` in VS Code vs `context_servers` in Zed), deprecated transports (`/sse`, `serverUrl`), broken commands, hardcoded secrets, misplaced plugin `hooks.json`, `SKILL.md` frontmatter, and legacy rules.
- **Multi-Harness Awareness & `git diff` Drift:**
  - Distinguishes healthy symlinks, intentional cross-harness mirrors (SSOT candidates), precedence shadows (Global vs Project), and drifted files with unified `git diff` (`similar`) + one-click sync.
- **Hardware Profiler & Local LLM Capacity Calculator:**
  - Measures real CPU, RAM (`sysinfo`), multi-vendor GPU/VRAM (NVIDIA `nvidia-smi`, AMD `rocm-smi`, Linux DRM `sysfs`, Windows 64-bit `qwMemorySize`, macOS unified memory), synthetic micro-benchmark (RAM GB/s, CPU FP32 GFLOPS, cold vs cached disk read MB/s), live local runtime ports, and parameter capacity matrix (3B–120B).
- **Interfaces:** Native Desktop GUI (`eframe`/`egui`), CLI, HTTP API (`web`), and MCP stdio server (`mcp`).

## Quick Start

On Windows, download `llms-drive-analyzer-setup.exe` from Releases. The installer lets you change the destination, choose whether to install IDE integration, and configure shortcuts. The default destination is `%LOCALAPPDATA%\Programs\LLMs Drive Analyzer`.

To build from source:

```bash
cargo build --release

# Launch native desktop GUI
./target/release/llms-drive-analyzer

# CLI commands
./target/release/llms-drive-analyzer scan [--deep] [--roots /path/to/projects]
./target/release/llms-drive-analyzer doctor [--deep]
./target/release/llms-drive-analyzer diff <path_a> <path_b>
./target/release/llms-drive-analyzer toggle-plugin <plugin_dir> --enabled false
./target/release/llms-drive-analyzer hardware
./target/release/llms-drive-analyzer web --port 7842
./target/release/llms-drive-analyzer mcp
```


## MCP result and write limits

The MCP server uses local stdio. It supports discovery for MCP `2026-07-28` and the legacy initialize flow. Start with `scan_ai_ecosystem`, then use `read_audit_page` with the returned `audit_id`. Each process retains its latest scan. A new scan replaces it. Responses are capped at 8 KiB of JSON. Use the cursor with the same filters for the next page.

Drift results describe changed ranges. The desktop app and CLI show the full comparison. Clients that support MCP Apps can render the scan summary in chat.

Installs register the server in read-only mode. To enable approved syncs, plugin changes or export to a new folder, change the client command arguments to `mcp --allow-changes`. Approve each write before passing `confirm: true`. Sync and plugin changes require a backup.
