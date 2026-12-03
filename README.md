# Drive Analyzer (`drive-analyzer`)

A fast Windows disk space & 3-stage BLAKE3 duplicate analyzer built in Rust with a **native desktop UI (`eframe`/`egui`)**, **in-app confirmation-gated Recycle-Bin cleanup**, **real-time scan progress**, and an **Antigravity MCP plugin** (plus optional Web UI).

## Quick Start (Native Desktop App)

```powershell
# Build from source (bundles web assets first if you modified web/)
cd web && npm ci && node build.mjs && cd ..
cargo build --release

# Launch the native Windows desktop GUI (default command)
.\target\release\drive-analyzer.exe

# CLI scan + seed initial proposals
.\target\release\drive-analyzer.exe scan C:\ D:\ --min-dup-mb 1

# Optional browser Web UI (http://127.0.0.1:7842)
.\target\release\drive-analyzer.exe web --port 7842
```

By default, `drive-analyzer` uses `./data` if present, `<exe_dir>/data` if present, or `%LOCALAPPDATA%\drive-analyzer` (override with `--data-dir <path>`).

## Key Features

- **Native Desktop UI (`drive-analyzer.exe`)**:
  - **Real-time scan progress**: Phase pill (`SCANNING DRIVES`, `PARTIAL BLAKE3`, `FULL BLAKE3`, `ANALYZING`, `SAVING`), smooth progress bar, percentage, elapsed timer, and live file/GB counters.
  - **Clear Proposal Actions**: `Queue for Cleanup` / `Queued ✓`, `Clean Now…`, `Skip (Keep Files)` / `Restore`, and `Discard Card` (removes only the UI card).
  - **Confirmation-Gated Execution Inside the App**: Clicking **Clean Queued Items** or **Clean Now…** opens a confirmation modal listing every target path with a hard safety blocklist check (`C:\Windows`, `WinSxS`, drive roots, `pagefile.sys`, etc. are blocked), lets you pick **Move to Windows Recycle Bin** (native `SHFileOperationW`, reversible) or **Permanently Delete** (for oversized cache files), requires an explicit confirmation checkbox, and shows live per-path results.
  - **Explorer & LLM Integration**: One-click `Open` in Windows Explorer on any path, plus built-in **Connect LLM** (Ollama, OpenAI-compatible APIs, or Google Gemini).
- **MCP Server + Antigravity MCP App**:
  - Run `drive-analyzer.exe mcp --data-dir D:\Documents\Trabajo\personal\drive-analyzer\data` (or via the Antigravity plugin at `C:\Users\Moncho\.gemini\config\plugins\drive-analyzer\`).
  - Exposes `open_drive_dashboard` (`ui://drive-analyzer/app.html`), `scan_drives`, `get_space_summary`, `browse_folder`, `get_duplicates`, `get_reclaimable`, `search_files`, `propose_cleanup`, `list_proposals`, `update_proposal_status`, `delete_proposal`, and `generate_cleanup_script`.

## CI/CD & Releases

- **CI (`.github/workflows/ci.yml`)**: Runs on every push to `main` and pull request on `windows-latest` — rebuilds `web/` assets, enforces `cargo clippy --all-targets -- -D warnings`, runs `cargo test --verbose`, builds `--release`, and uploads `drive-analyzer.exe` as a workflow artifact.
- **Release (`.github/workflows/release.yml`)**: Triggers on version tags (`v*`) or manual dispatch — tests, builds `--release`, and publishes a GitHub Release with `drive-analyzer-windows-x64.zip` and `SHA256SUMS.txt`.
