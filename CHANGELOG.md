# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.1](https://github.com/leodamac/llms-drive-analyzer/compare/v0.2.0...v0.2.1) - 2026-12-11

### Added

- *(gui)* add Copy Path, Copy Result, and Export Agent Wiki (OKF) buttons
- *(wiki)* add OKF (Open Knowledge Format) + llms.txt agent-friendly wiki generator (CLI & MCP)
- *(web,mcp)* add OS-theme-aware Web UI and MCP App resource (ui://llms-drive-analyzer/app.html)
- *(llm)* restore multi-provider LLM client (Ollama/OpenAI/Gemini) for ecosystem advice
- *(plugin,ci)* decouple OS-agnostic multi-IDE plugin zip and standalone MCP configs from exe
- *(logger)* restore rotating file logger using cross-platform data_local_dir
- *(gui)* add OS theme awareness, WCAG AA light/dark palettes, font scaling, icon, and update modal
- *(plugin)* add complete AI plugin bundle (plugin.json, mcp_config, rules, SKILL.md)
- *(gui)* add live scan progress counters, phase indicator, and update check button
- *(updater)* restore GitHub Releases self-updater targeting llms-drive-analyzer

### Fixed

- *(catalog,validator)* parse multiline YAML frontmatter and exempt gemini-extension.json from native plugin hooks rule
- *(gui)* fix collapsing ID collision, wrap subtabs responsively, and paginate large artifact lists
- *(server)* add socket read/write timeouts and max HTTP header limit
- *(drift)* fail-fast on malformed config.json, write atomically, and cap diff file size at 2 MiB
- *(llm)* pipe JSON payload via stdin and hide console window on Windows
- *(hardware)* use targeted sysinfo RefreshKind, CREATE_NO_WINDOW, and RAII AlignedBuf
- *(catalog)* skip cloud-only OneDrive placeholders to prevent unintended downloads

### Other

- enable git_only in release-plz and chain release-assets automatically
- release v0.2.0
- embed full Windows PE version metadata and publish SHA256SUMS.txt
- *(catalog)* deduplicate visited directories during recursive walk
- *(catalog)* cache OS global paths once per scan via ScanEnv
- configure release-plz auto SemVer (3-part), semantic PR check, and tag-driven asset uploads
- optimize workflow caching/concurrency and package AI plugin zip on release

### Security

- *(updater)* pin GitHub repo URL, enforce mandatory SHA-256, and isolate staging dir

## [0.2.0](https://github.com/leodamac/llms-drive-analyzer/releases/tag/v0.2.0) - 2026-12-11

### Added

- *(gui)* add Copy Path, Copy Result, and Export Agent Wiki (OKF) buttons
- *(wiki)* add OKF (Open Knowledge Format) + llms.txt agent-friendly wiki generator (CLI & MCP)
- *(web,mcp)* add OS-theme-aware Web UI and MCP App resource (ui://llms-drive-analyzer/app.html)
- *(llm)* restore multi-provider LLM client (Ollama/OpenAI/Gemini) for ecosystem advice
- *(plugin,ci)* decouple OS-agnostic multi-IDE plugin zip and standalone MCP configs from exe
- *(logger)* restore rotating file logger using cross-platform data_local_dir
- *(gui)* add OS theme awareness, WCAG AA light/dark palettes, font scaling, icon, and update modal
- *(plugin)* add complete AI plugin bundle (plugin.json, mcp_config, rules, SKILL.md)
- *(gui)* add live scan progress counters, phase indicator, and update check button
- *(updater)* restore GitHub Releases self-updater targeting llms-drive-analyzer

### Fixed

- *(catalog,validator)* parse multiline YAML frontmatter and exempt gemini-extension.json from native plugin hooks rule
- *(gui)* fix collapsing ID collision, wrap subtabs responsively, and paginate large artifact lists
- *(server)* add socket read/write timeouts and max HTTP header limit
- *(drift)* fail-fast on malformed config.json, write atomically, and cap diff file size at 2 MiB
- *(llm)* pipe JSON payload via stdin and hide console window on Windows
- *(hardware)* use targeted sysinfo RefreshKind, CREATE_NO_WINDOW, and RAII AlignedBuf
- *(catalog)* skip cloud-only OneDrive placeholders to prevent unintended downloads

### Other

- embed full Windows PE version metadata and publish SHA256SUMS.txt
- *(catalog)* deduplicate visited directories during recursive walk
- *(catalog)* cache OS global paths once per scan via ScanEnv
- configure release-plz auto SemVer (3-part), semantic PR check, and tag-driven asset uploads
- optimize workflow caching/concurrency and package AI plugin zip on release

### Security

- *(updater)* pin GitHub repo URL, enforce mandatory SHA-256, and isolate staging dir
