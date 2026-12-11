# Installing `llms-drive-analyzer` Plugin or MCP-Only

On Windows, download `llms-drive-analyzer-setup.exe` from Releases and select the IDE integration component. On the next page, check the clients you want to connect. Codex, Google Antigravity, Claude Code, Claude Desktop, Cursor, Windsurf, VS Code and Zed all launch the same installed MCP executable. Setup writes each registration in the client's user configuration. The default application folder is `%LOCALAPPDATA%\Programs\LLMs Drive Analyzer`.

Use **Configure IDE Plugins & MCP** from the Start menu to connect the installed executable to your IDEs. Existing plugin folders and existing MCP registrations under the same server name are kept. On uninstall, unchanged MCP configurations are restored to their original contents. If you edited a configuration after setup, it is kept as-is. Remove the Drive Analyzer registration manually if it is still present in that edited file.

For a source build, use the files in this directory, build with `cargo build --release`, and place the resulting binary on your `PATH`.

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
