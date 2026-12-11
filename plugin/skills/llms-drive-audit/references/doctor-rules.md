# Config Doctor Rules Reference (`llms-drive-analyzer`)

Detailed specification rationale and remediation steps for every diagnostic emitted by `run_ai_doctor`.

## MCP Rules
- **`MCP001-HARDCODED-SECRET`** (`ERROR`): A secret/API key pattern (`sk-`, `ghp_`, `AIzaSy`, `xoxb-`) was found in a project-scoped MCP config. **Fix:** Move secrets to environment variables or user-level global config and rotate the exposed key.
- **`MCP003-INVALID-JSON`** (`ERROR`): Malformed or empty JSON file. **Fix:** Repair JSON syntax (minimum valid MCP file is `{"mcpServers": {}}` or `{"servers": {}}` for VS Code).
- **`MCP004-VSCODE-WRONG-KEY`** (`ERROR`): VS Code `mcp.json` requires top-level `"servers"`, not `"mcpServers"`. **Fix:** Rename `"mcpServers"` to `"servers"`.
- **`MCP005-ZED-WRONG-KEY`** (`ERROR`): Zed `settings.json` requires `"context_servers"`, not `"mcpServers"`. **Fix:** Move entries under `"context_servers"`.
- **`MCP006-MISSING-TRANSPORT`** (`ERROR`): Server entry defines neither `"command"` (stdio) nor `"url"` (Streamable HTTP).
- **`MCP007-LEGACY-SERVERURL`** (`WARN`): Uses legacy `"serverUrl"` key in Antigravity. **Fix:** Rename to `"url"`.
- **`MCP008-LEGACY-SSE`** (`ERROR`): Points to deprecated HTTP+SSE `/sse` endpoint in Antigravity. **Fix:** Use Streamable HTTP (`/mcp`) or a stdio bridge like `mcp-remote`.
- **`MCP009-BROKEN-COMMAND-PATH`** (`ERROR`): Explicit executable path in `"command"` does not exist on disk.

## Skill Rules (Anthropic / `agentskills.io` Spec)
- **`SKILL001-MISSING-FRONTMATTER`** (`ERROR`): `SKILL.md` lacks YAML frontmatter (`--- ... ---`), breaking Level 1 discovery.
- **`SKILL002-MISSING-NAME`** (`WARN`): Frontmatter omits `name` (max 64 chars, kebab-case).
- **`SKILL003-MISSING-DESCRIPTION`** (`ERROR`): Frontmatter omits `description` (third-person trigger description, max 1024 chars).
- **`SKILL004-OVERSIZED`** (`WARN`): `SKILL.md` exceeds 500 lines (~3k–5k tokens). Per `agentskills.io` Progressive Disclosure, move dense reference tables/specs into `references/*.md` (1 level deep) and link them from `SKILL.md`.

## Plugin & Rule Checks
- **`PLUG002-MISPLACED-HOOKS`** (`ERROR`): Native Antigravity plugin (`plugin.json`) places `hooks.json` in `hooks/hooks.json` instead of `<plugin_dir>/hooks.json`.
- **`RULE001-LEGACY-CURSORRULES`** (`WARN`): Legacy `.cursorrules` in root. **Fix:** Migrate to `.cursor/rules/*.mdc`.
- **`RULE002-LEGACY-WINDSURFRULES`** (`WARN`): Legacy `.windsurfrules`. **Fix:** Migrate to `.windsurf/rules/*.md`.
- **`RULE003-COPILOT-WRONG-DIR`** (`ERROR`): `copilot-instructions.md` outside `.github/`.
- **`RULE004-INVALID-TRIGGER`** (`ERROR`): Invalid Antigravity rule `trigger` (allowed: `always_on`, `model_decision`, `glob`, `manual`).
- **`RULE005-CONTEXT-BLOAT`** (`WARN`): Rule file exceeds ~4,000 tokens. Trim or convert to an on-demand skill.
