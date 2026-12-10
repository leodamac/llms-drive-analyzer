# Installing `llms-drive-analyzer` Plugin or MCP-Only

The plugin bundle (`llms-drive-analyzer-plugin.zip`) is OS-agnostic and does not embed any binary. Install the `llms-drive-analyzer` binary for your OS (or build with `cargo build --release`) and place it on your `PATH`.

## 1. Antigravity / Gemini CLI (Full Plugin: MCP + Rules + Skill)
Extract into `~/.gemini/config/plugins/llms-drive-analyzer/` or register via `plugins.json`.

## 2. Claude Code (Full Plugin)
Uses `.claude-plugin/plugin.json`, `mcp_config.json`, `rules/AGENTS.md`, and `skills/llms-drive-audit/SKILL.md`.

## 3. Cursor / Windsurf / Cline / Roo Code (MCP-Only)
Merge `mcp_config.json` (`"mcpServers"`) into your client's MCP config (`~/.cursor/mcp.json`, `~/.codeium/windsurf/mcp_config.json`, etc.).

## 4. VS Code / GitHub Copilot (MCP-Only)
Copy or merge `vscode-mcp.json` (`"servers"`) into `.vscode/mcp.json` or your user `mcp.json`.

## 5. Zed (MCP-Only)
Add under `"context_servers"` in `settings.json`:
```json
{
  "context_servers": {
    "llms-drive-analyzer": {
      "command": { "path": "llms-drive-analyzer", "args": ["mcp"] }
    }
  }
}
```
