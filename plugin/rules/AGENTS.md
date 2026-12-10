# LLMs Drive Analyzer Plugin Rules

- Before modifying global or project AI configs (`.agents/`, `.claude/`, `.cursor/`, `.vscode/mcp.json`, `~/.gemini/config/`), run `scan_ai_ecosystem` and `run_ai_doctor` via the `llms-drive-analyzer` MCP server.
- Never delete duplicated skills/rules across different harnesses blindly; inspect `multi_harness` overlap classifications (`DriftedMultiHarness`, `MirroredMultiHarness`, `PrecedenceShadow`, `SymlinkedMultiHarness`) and call `get_ai_drift_diff` before syncing.
- Before recommending a local LLM quantization or parameter size, call `get_hardware_and_capacity` to use measured VRAM, RAM bandwidth, and cold/cached disk throughput.
