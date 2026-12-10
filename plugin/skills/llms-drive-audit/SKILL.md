---
name: llms-drive-audit
description: >-
  Audit all local AI harnesses, MCP servers, skills, rules, plugins, multi-harness drift,
  and local LLM hardware capacity using the llms-drive-analyzer MCP server.
---

# LLMs Drive Audit Procedure

Use this workflow whenever the user wants to audit, clean, deduplicate, troubleshoot, or size their local AI/LLM ecosystem.

## 1. Ecosystem Scan (Normal -> Optional Deep)
1. Call `scan_ai_ecosystem` with `{"deep": false}` (fast scan of cross-platform global paths + project roots).
2. Summarize discovered artifacts by harness, kind, and estimated token budget.
3. If `scan.offer_deep_scan` is `true` and the user suspects non-standard installs or local models elsewhere, offer to re-run with `{"deep": true}`.

## 2. Config Doctor (Spec Linter)
1. Call `run_ai_doctor` to surface `ERROR`, `WARN`, and `INFO` diagnostics across MCPs, plugins, skills, rules, and hooks.
2. Prioritize `ERROR` findings first (hardcoded secrets, wrong MCP root key like `mcpServers` in VS Code/Zed, legacy `/sse` in Antigravity, misplaced `hooks/hooks.json`, missing `SKILL.md` frontmatter).

## 3. Multi-Harness Drift & Deduplication
1. Inspect `multi_harness.groups` from the scan result.
2. For `DriftedMultiHarness`, call `get_ai_drift_diff(path_a, path_b)` and show the unified diff before proposing a sync.
3. For `MirroredMultiHarness`, recommend Single Source of Truth (symlink or `plugins.json`/`skills.json` manifest) instead of blind deletion.
4. To enable/disable Antigravity plugins granularly, call `toggle_ai_plugin`.

## 4. Hardware & Local LLM Capacity
1. Call `get_hardware_and_capacity` to get measured CPU, RAM, multi-vendor GPU/VRAM, RAM bandwidth (GB/s), cold vs cached disk read (MB/s), and live local runtime ports.
2. Recommend parameter tiers (`3B..120B`) and quantizations (`Q4_K_M`, `Q6_K`, `Q8_0`) grounded strictly in the measured capacity matrix.
