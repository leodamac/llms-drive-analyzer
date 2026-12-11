#![allow(dead_code)]
//! GitHub Releases auto-updater: checks latest release, verifies SHA-256,
//! stages replacement binary, and triggers a clean self-replace & restart.

fn strip_win_long_path(p: &str) -> String {
    p.trim_start_matches(r"\\?\").to_string()
}
use anyhow::{anyhow, bail, Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const CURRENT_VERSION: &str = match option_env!("APP_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/leodamac/llms-drive-analyzer/releases/latest";
const WINDOWS_EXE_ASSET_NAME: &str = "llms-drive-analyzer.exe";
const WINDOWS_SETUP_ASSET_NAME: &str = "llms-drive-analyzer-setup.exe";
const UPDATE_PREFS_FILE: &str = "update_prefs.json";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub name: String,
    pub body: String,
    pub html_url: String,
    pub published_at: String,
    pub exe_download_url: Option<String>,
    pub exe_size: u64,
    pub exe_sha256: Option<String>,
    #[serde(default)]
    pub uses_setup: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdatePrefs {
    pub skipped_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpdateAvailable(ReleaseInfo),
    UpToDate { latest_version: String },
}

#[derive(Debug, Clone, Default)]
pub struct UpdateInstallState {
    pub running: bool,
    pub stage: String,
    pub message: String,
    pub ready_to_exit: bool,
    pub error: Option<String>,
}

/// Parse a semantic version string such as `v0.1.2`, `0.1.2`, or `1.2.0-beta.1`.
/// Returns `(major, minor, patch, is_prerelease)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let without_build = trimmed.split('+').next()?.trim();
    let (core, is_prerelease) = match without_build.split_once('-') {
        Some((c, pre)) if !pre.trim().is_empty() => (c.trim(), true),
        _ => (without_build, false),
    };

    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let major = parts[0].parse::<u64>().ok()?;
    let minor = parts[1].parse::<u64>().ok()?;
    let patch = if parts.len() == 3 {
        parts[2].parse::<u64>().ok()?
    } else {
        0
    };
    Some((major, minor, patch, is_prerelease))
}

/// Return `true` when `candidate` is strictly newer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let Some((cmaj, cmin, cpat, cpre)) = parse_semver(current) else {
        return false;
    };
    let Some((nmaj, nmin, npat, npre)) = parse_semver(candidate) else {
        return false;
    };
    match (nmaj, nmin, npat).cmp(&(cmaj, cmin, cpat)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => cpre && !npre,
    }
}

/// Restrict download and release links to official GitHub HTTPS origins.
pub fn is_trusted_github_url(url: &str) -> bool {
    let u = url.trim();
    u.starts_with("https://github.com/leodamac/llms-drive-analyzer/")
        || u.starts_with("https://objects.githubusercontent.com/")
        || u.starts_with("https://release-assets.githubusercontent.com/")
        || u.starts_with("https://api.github.com/repos/leodamac/llms-drive-analyzer/")
}

/// Parse GitHub's native release asset `digest` field (e.g. `sha256:<64-hex>`)
/// and return the lowercase 64-character hex digest.
pub fn parse_sha256_digest(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))?;
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

/// Parse the GitHub `/releases/latest` JSON payload into a validated [`ReleaseInfo`].
pub fn parse_github_release_json(raw: &str) -> Result<ReleaseInfo> {
    let val: Value = serde_json::from_str(raw).context("Invalid GitHub release JSON")?;
    if val["draft"].as_bool() == Some(true) {
        bail!("Latest GitHub release is a draft");
    }
    if val["prerelease"].as_bool() == Some(true) {
        bail!("Latest GitHub release is a prerelease");
    }

    let tag_name = val["tag_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Missing tag_name in GitHub release JSON"))?
        .to_string();

    if parse_semver(&tag_name).is_none() {
        bail!("Unrecognized release version tag: {}", tag_name);
    }
    let version = tag_name.trim_start_matches(['v', 'V']).to_string();

    let name = val["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&tag_name)
        .to_string();

    let body = val["body"].as_str().unwrap_or("").to_string();
    let html_url = val["html_url"]
        .as_str()
        .map(str::trim)
        .filter(|u| is_trusted_github_url(u))
        .ok_or_else(|| anyhow!("Untrusted or missing html_url in GitHub release JSON"))?
        .to_string();
    let published_at = val["published_at"].as_str().unwrap_or("").to_string();

    let mut exe_download_url = None;
    let mut exe_size = 0u64;
    let mut exe_sha256 = None;
    let mut uses_setup = false;

    if let Some(assets) = val["assets"].as_array() {
        for asset in assets {
            let Some(asset_name) = asset["name"].as_str() else {
                continue;
            };
            let Some(dl_url) = asset["browser_download_url"]
                .as_str()
                .map(str::trim)
                .filter(|u| is_trusted_github_url(u))
            else {
                continue;
            };
            if asset_name == WINDOWS_SETUP_ASSET_NAME
                || (asset_name == WINDOWS_EXE_ASSET_NAME && !uses_setup)
            {
                exe_download_url = Some(dl_url.to_string());
                exe_size = asset["size"].as_u64().unwrap_or(0);
                exe_sha256 = asset["digest"].as_str().and_then(parse_sha256_digest);
                uses_setup = asset_name == WINDOWS_SETUP_ASSET_NAME;
            }
        }
    }

    Ok(ReleaseInfo {
        tag_name,
        version,
        name,
        body,
        html_url,
        published_at,
        exe_download_url,
        exe_size,
        exe_sha256,
        uses_setup,
    })
}

pub fn load_update_prefs(data_dir: &Path) -> UpdatePrefs {
    let path = data_dir.join(UPDATE_PREFS_FILE);
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<UpdatePrefs>(&s).ok())
        .unwrap_or_default()
}

pub fn save_skipped_version(data_dir: &Path, version: &str) -> Result<()> {
    fs::create_dir_all(data_dir)?;
    let prefs = UpdatePrefs {
        skipped_version: Some(version.trim().trim_start_matches(['v', 'V']).to_string()),
    };
    let path = data_dir.join(UPDATE_PREFS_FILE);
    fs::write(path, serde_json::to_string_pretty(&prefs)?)?;
    Ok(())
}

/// Remove any leftover `<exe>.bak` created by a previous self-update.
pub fn cleanup_stale_backup_exe() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut bak_os = exe.into_os_string();
    bak_os.push(".bak");
    let bak_path = PathBuf::from(bak_os);
    if bak_path.exists() {
        let _ = fs::remove_file(bak_path);
    }
}

fn hidden_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn curl_get_text(url: &str, timeout_secs: u64) -> Result<String> {
    if !is_trusted_github_url(url) {
        bail!("Refusing untrusted update URL: {}", url);
    }
    let ua_header = format!("User-Agent: drive-analyzer/{}", CURRENT_VERSION);
    let output = hidden_command("curl.exe")
        .arg("-fsSL")
        .arg("--connect-timeout")
        .arg("5")
        .arg("--max-time")
        .arg(timeout_secs.to_string())
        .arg("-H")
        .arg("Accept: application/vnd.github+json")
        .arg("-H")
        .arg(&ua_header)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("Failed to execute curl.exe")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        bail!("GitHub request failed: {}", err.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn curl_download_file(url: &str, dest: &Path, timeout_secs: u64) -> Result<()> {
    if !is_trusted_github_url(url) {
        bail!("Refusing untrusted download URL: {}", url);
    }
    let ua_header = format!("User-Agent: drive-analyzer/{}", CURRENT_VERSION);
    let output = hidden_command("curl.exe")
        .arg("-fsSL")
        .arg("--connect-timeout")
        .arg("10")
        .arg("--max-time")
        .arg(timeout_secs.to_string())
        .arg("-H")
        .arg(&ua_header)
        .arg("-o")
        .arg(dest)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("Failed to execute curl.exe for download")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        bail!("Download failed: {}", err.trim());
    }
    Ok(())
}

fn ps_single_quote(s: &str) -> String {
    s.replace('\'', "''")
}

fn compute_file_sha256(path: &Path) -> Result<String> {
    let p = ps_single_quote(&path.to_string_lossy());
    let script = format!("(Get-FileHash -LiteralPath '{}' -Algorithm SHA256).Hash", p);
    let output = hidden_command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("Failed to invoke powershell.exe for SHA-256 check")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        bail!("SHA-256 computation failed: {}", err.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim()
        .to_ascii_lowercase())
}

fn check_dir_writable(dir: &Path) -> Result<()> {
    let probe = dir.join(format!(".drive-analyzer-write-test-{}", std::process::id()));
    fs::write(&probe, b"ok").with_context(|| {
        format!(
            "Installation folder '{}' is not writable. Please download the update manually from GitHub.",
            dir.display()
        )
    })?;
    let _ = fs::remove_file(probe);
    Ok(())
}

fn set_install_progress(state: &Arc<Mutex<UpdateInstallState>>, stage: &str, message: &str) {
    let mut st = state.lock();
    st.stage = stage.to_string();
    st.message = message.to_string();
}

fn set_install_error(state: &Arc<Mutex<UpdateInstallState>>, err: &str) {
    crate::logger::error(&format!("Update install failed: {}", err));
    let mut st = state.lock();
    st.running = false;
    st.stage = "error".to_string();
    st.error = Some(err.to_string());
    st.message = err.to_string();
}

/// Query GitHub Releases for the latest stable release and compare with `CURRENT_VERSION`.
pub fn check_for_update() -> Result<UpdateCheckOutcome> {
    let raw = curl_get_text(LATEST_RELEASE_API_URL, 12)?;
    let info = parse_github_release_json(&raw)?;
    if is_newer_version(CURRENT_VERSION, &info.version) {
        Ok(UpdateCheckOutcome::UpdateAvailable(info))
    } else {
        Ok(UpdateCheckOutcome::UpToDate {
            latest_version: info.version,
        })
    }
}

/// Download, verify SHA-256, and launch a detached helper that replaces
/// the running executable and restarts Drive Analyzer once the process exits.
pub fn install_update_bg(release: ReleaseInfo, state: Arc<Mutex<UpdateInstallState>>) {
    {
        let mut st = state.lock();
        if st.running {
            return;
        }
        st.running = true;
        st.ready_to_exit = false;
        st.error = None;
        st.stage = "preparing".to_string();
        st.message = format!("Preparing update to v{}...", release.version);
    }

    std::thread::spawn(move || {
        if let Err(e) = run_install_pipeline(&release, &state) {
            set_install_error(&state, &e.to_string());
        }
    });
}

fn run_install_pipeline(release: &ReleaseInfo, state: &Arc<Mutex<UpdateInstallState>>) -> Result<()> {
    let asset_name = if release.uses_setup {
        WINDOWS_SETUP_ASSET_NAME
    } else {
        WINDOWS_EXE_ASSET_NAME
    };
    let exe_url = release
        .exe_download_url
        .as_deref()
        .filter(|u| is_trusted_github_url(u))
        .ok_or_else(|| {
            anyhow!(
                "Release {} does not contain a valid {} asset.",
                release.tag_name,
                asset_name
            )
        })?;

    let raw_exe = std::env::current_exe().context("Could not determine current executable path")?;
    let cur_exe = PathBuf::from(strip_win_long_path(&raw_exe.to_string_lossy()));
    let exe_dir = cur_exe
        .parent()
        .ok_or_else(|| anyhow!("Executable has no parent folder"))?;
    let staging_parent = if release.uses_setup {
        std::env::temp_dir()
    } else {
        check_dir_writable(exe_dir)?;
        exe_dir.to_path_buf()
    };

    let pid = std::process::id();
    let attempt = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let staging_dir = staging_parent.join(format!(".llms-drive-analyzer-update-{pid}-{attempt}"));
    fs::create_dir(&staging_dir).context("Failed to create isolated update staging folder")?;

    let new_exe = staging_dir.join(asset_name);
    set_install_progress(
        state,
        "downloading",
        &format!("Downloading v{} ({asset_name})...", release.version),
    );
    curl_download_file(exe_url, &new_exe, 180)?;

    let expected = release.exe_sha256.as_deref().ok_or_else(|| {
        anyhow!(
            "Refusing to install {}: release is missing a verified SHA-256 digest",
            asset_name
        )
    })?;
    set_install_progress(state, "verifying", "Verifying SHA-256 digest...");
    let actual = compute_file_sha256(&new_exe)?;
    if actual != expected {
        bail!(
            "SHA-256 mismatch for {} (expected {}, got {})",
            asset_name,
            expected,
            actual
        );
    }

    let new_meta = fs::metadata(&new_exe).with_context(|| {
        format!(
            "Downloaded executable was not found at {}",
            new_exe.display()
        )
    })?;
    if new_meta.len() < 100 * 1024 {
        bail!("Downloaded executable looks invalid (too small: {} bytes)", new_meta.len());
    }

    if release.uses_setup {
        set_install_progress(state, "launching", "Opening Windows Setup...");
        let status = Command::new(&new_exe)
            .arg("/SP-")
            .status()
            .context("Could not open Windows Setup")?;
        let _ = fs::remove_file(&new_exe);
        let _ = fs::remove_dir(&staging_dir);
        let mut st = state.lock();
        st.running = false;
        st.stage = "finished".to_string();
        if !status.success() {
            st.error = Some(format!("Windows Setup exited with {status}"));
        } else {
            st.ready_to_exit = true;
        }
        return Ok(());
    }

    set_install_progress(state, "launching", "Launching installer helper...");
    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    let log_dir = dirs::data_local_dir()
        .unwrap_or_else(|| exe_dir.to_path_buf())
        .join("llms-drive-analyzer")
        .join("logs");
    let _ = fs::create_dir_all(&log_dir);
    let log_file = log_dir.join("update-helper.log");
    spawn_apply_update_helper(pid, &new_exe, &cur_exe, &staging_dir, &cli_args, &log_file)?;

    let mut st = state.lock();
    st.running = false;
    st.stage = "ready_to_restart".to_string();
    st.message = "Restarting Drive Analyzer...".to_string();
    st.ready_to_exit = true;
    Ok(())
}

/// Write `args.json` + `apply_update.ps1` inside `staging_dir` and launch a hidden,
/// independent PowerShell helper that waits for `old_pid`, replaces `target_exe`
/// with `source_exe`, and relaunches `target_exe`.
fn spawn_apply_update_helper(
    old_pid: u32,
    source_exe: &Path,
    target_exe: &Path,
    staging_dir: &Path,
    cli_args: &[String],
    log_file: &Path,
) -> Result<()> {
    let args_file = staging_dir.join("args.json");
    let args_json = serde_json::to_string(cli_args)?;
    fs::write(&args_file, args_json).context("Failed to write update args file")?;

    let script_path = staging_dir.join("apply_update.ps1");
    let ps_script = r#"param(
    [int]$OldPid,
    [string]$SourceExe,
    [string]$TargetExe,
    [string]$StagingDir,
    [string]$ArgsFile,
    [string]$LogFile
)

$ErrorActionPreference = "Stop"

function Log([string]$msg) {
    if ($LogFile) {
        try {
            $ts = (Get-Date).ToString("yyyy-MM-dd HH:mm:ss")
            Add-Content -LiteralPath $LogFile -Value "[$ts] $msg" -Encoding UTF8
        } catch {}
    }
}

Log "Helper started (OldPid=$OldPid, TargetExe=$TargetExe)"

for ($w = 0; $w -lt 150; $w++) {
    if (-not (Get-Process -Id $OldPid -ErrorAction SilentlyContinue)) {
        break
    }
    Start-Sleep -Milliseconds 200
}

$bak = "$TargetExe.bak"
$replaced = $false
for ($i = 0; $i -lt 40; $i++) {
    try {
        if (Test-Path -LiteralPath $bak) {
            Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue
        }
        if (Test-Path -LiteralPath $TargetExe) {
            Move-Item -LiteralPath $TargetExe -Destination $bak -Force
        }
        Copy-Item -LiteralPath $SourceExe -Destination $TargetExe -Force
        $replaced = $true
        break
    } catch {
        Log "Replace attempt $($i + 1) failed: $($_.Exception.Message)"
        if ((-not (Test-Path -LiteralPath $TargetExe)) -and (Test-Path -LiteralPath $bak)) {
            try { Move-Item -LiteralPath $bak -Destination $TargetExe -Force } catch {}
        }
        Start-Sleep -Milliseconds 250
    }
}

if (-not $replaced) {
    Log "Giving up after 40 replace attempts."
    exit 1
}
Log "Replaced binary successfully."

$cliArgs = @()
if ($ArgsFile -and (Test-Path -LiteralPath $ArgsFile)) {
    try {
        $rawArgs = Get-Content -LiteralPath $ArgsFile -Raw
        if ($rawArgs -and $rawArgs.Trim() -ne "[]") {
            $parsed = ConvertFrom-Json -InputObject $rawArgs
            if ($parsed -is [System.Array]) {
                $cliArgs = [string[]]$parsed
            } elseif ($null -ne $parsed) {
                $cliArgs = @([string]$parsed)
            }
        }
    } catch {
        Log "Failed parsing ArgsFile: $($_.Exception.Message)"
    }
}

$targetDir = Split-Path -Parent $TargetExe
try {
    if ($cliArgs.Count -gt 0) {
        Start-Process -FilePath $TargetExe -WorkingDirectory $targetDir -ArgumentList $cliArgs
    } else {
        Start-Process -FilePath $TargetExe -WorkingDirectory $targetDir
    }
    Log "Relaunched $TargetExe cleanly."
} catch {
    Log "Start-Process failed: $($_.Exception.Message)"
    exit 1
}

Start-Sleep -Milliseconds 400
Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $StagingDir -Recurse -Force -ErrorAction SilentlyContinue
Log "Cleanup complete."
"#;
    fs::write(&script_path, ps_script).context("Failed to write update helper script")?;

    let (stdout_cfg, stderr_cfg) = match fs::OpenOptions::new().create(true).append(true).open(log_file) {
        Ok(out_f) => match out_f.try_clone() {
            Ok(err_f) => (Stdio::from(out_f), Stdio::from(err_f)),
            Err(_) => (Stdio::from(out_f), Stdio::null()),
        },
        Err(_) => (Stdio::null(), Stdio::null()),
    };

    let mut spawn_cmd = Command::new("powershell.exe");
    spawn_cmd
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script_path)
        .arg("-OldPid")
        .arg(old_pid.to_string())
        .arg("-SourceExe")
        .arg(source_exe)
        .arg("-TargetExe")
        .arg(target_exe)
        .arg("-StagingDir")
        .arg(staging_dir)
        .arg("-ArgsFile")
        .arg(&args_file)
        .arg("-LogFile")
        .arg(log_file)
        .stdin(Stdio::null())
        .stdout(stdout_cfg)
        .stderr(stderr_cfg);
    #[cfg(windows)]
    {
        spawn_cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    spawn_cmd
        .spawn()
        .context("Failed to start detached update helper")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert_eq!(parse_semver("v0.1.1"), Some((0, 1, 1, false)));
        assert_eq!(parse_semver("0.2"), Some((0, 2, 0, false)));
        assert_eq!(parse_semver("1.0.0-rc.1+build5"), Some((1, 0, 0, true)));
        assert_eq!(parse_semver("invalid"), None);

        assert!(is_newer_version("0.1.1", "v0.1.2"));
        assert!(is_newer_version("0.1.1", "0.2.0"));
        assert!(is_newer_version("1.0.0-rc.1", "1.0.0"));
        assert!(!is_newer_version("0.1.1", "0.1.1"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
        assert!(!is_newer_version("1.0.0", "1.0.0-beta.1"));
    }

    #[test]
    fn parse_github_release_extracts_exe_and_digest() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "name": "Drive Analyzer v0.2.0",
            "body": "Added auto-updater",
            "html_url": "https://github.com/leodamac/llms-drive-analyzer/releases/tag/v0.2.0",
            "published_at": "2026-12-04T03:00:00Z",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "llms-drive-analyzer.exe",
                    "size": 1234567,
                    "digest": "sha256:ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789",
                    "browser_download_url": "https://github.com/leodamac/llms-drive-analyzer/releases/download/v0.2.0/llms-drive-analyzer.exe"
                },
                {
                    "name": "evil.exe",
                    "size": 100,
                    "browser_download_url": "https://evil.example.com/evil.exe"
                }
            ]
        }"#;

        let info = parse_github_release_json(json).expect("valid release JSON should parse");
        assert_eq!(info.tag_name, "v0.2.0");
        assert_eq!(info.version, "0.2.0");
        assert_eq!(info.name, "Drive Analyzer v0.2.0");
        assert_eq!(info.body, "Added auto-updater");
        assert_eq!(info.exe_size, 1_234_567);
        assert!(!info.uses_setup);
        assert!(info.exe_download_url.is_some());
        assert_eq!(
            info.exe_sha256.as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );

        let setup_json = json.replace(WINDOWS_EXE_ASSET_NAME, WINDOWS_SETUP_ASSET_NAME);
        let setup = parse_github_release_json(&setup_json).expect("setup-only release should parse");
        assert!(setup.uses_setup);
        assert!(setup
            .exe_download_url
            .as_deref()
            .is_some_and(|url| url.ends_with(WINDOWS_SETUP_ASSET_NAME)));
        assert_eq!(setup.exe_sha256, info.exe_sha256);

        let draft_json = r#"{"tag_name":"v0.2.1","draft":true,"prerelease":false,"html_url":"https://github.com/rimacias/drive-analyzer/releases/tag/v0.2.1"}"#;
        assert!(parse_github_release_json(draft_json).is_err());

        let pre_json = r#"{"tag_name":"v0.2.1-rc1","draft":false,"prerelease":true,"html_url":"https://github.com/rimacias/drive-analyzer/releases/tag/v0.2.1-rc1"}"#;
        assert!(parse_github_release_json(pre_json).is_err());

        let untrusted_html = r#"{"tag_name":"v0.2.1","draft":false,"prerelease":false,"html_url":"https://evil.example.com/release"}"#;
        assert!(parse_github_release_json(untrusted_html).is_err());
    }

    #[test]
    fn parse_sha256_digest_validates_prefix_and_hex() {
        assert_eq!(
            parse_sha256_digest("sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
                .as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            parse_sha256_digest("SHA256:ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789")
                .as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );
        assert_eq!(
            parse_sha256_digest("md5:0123456789abcdef0123456789abcdef"),
            None
        );
        assert_eq!(parse_sha256_digest("sha256:short"), None);
        assert_eq!(
            parse_sha256_digest("sha256:zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"),
            None
        );
    }

    #[test]
    fn update_prefs_roundtrip_skipped_version() {
        let dir = TempDir::new().unwrap();
        assert_eq!(load_update_prefs(dir.path()).skipped_version, None);

        save_skipped_version(dir.path(), "v0.2.0").unwrap();
        let loaded = load_update_prefs(dir.path());
        assert_eq!(loaded.skipped_version.as_deref(), Some("0.2.0"));
    }

    #[cfg(windows)]
    #[test]
    fn update_helper_replaces_target_and_relaunches() {
        let dir = TempDir::new().unwrap();
        let staging_dir = dir.path().join("staging");
        fs::create_dir_all(&staging_dir).unwrap();

        let marker = dir.path().join("marker.txt");
        let target_cmd = dir.path().join("target.cmd");
        let source_cmd = staging_dir.join("source.cmd");
        let log_file = dir.path().join("helper.log");

        fs::write(&target_cmd, "@echo off\r\necho OLD\r\n").unwrap();
        fs::write(
            &source_cmd,
            format!("@echo off\r\necho RELAUNCHED > \"{}\"\r\n", marker.display()),
        )
        .unwrap();

        let mut child = Command::new("cmd.exe").args(["/c", "exit", "0"]).spawn().unwrap();
        let child_pid = child.id();
        let _ = child.wait();

        spawn_apply_update_helper(
            child_pid,
            &source_cmd,
            &target_cmd,
            &staging_dir,
            &[],
            &log_file,
        )
        .expect("helper should spawn");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while std::time::Instant::now() < deadline {
            if marker.exists() && !staging_dir.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }

        let helper_log = fs::read_to_string(&log_file).unwrap_or_default();
        let target_contents = fs::read_to_string(&target_cmd).unwrap_or_default();
        let marker_contents = fs::read_to_string(&marker).unwrap_or_default();

        assert!(
            target_contents.contains("RELAUNCHED"),
            "target was not replaced.\nLog:\n{}",
            helper_log
        );
        assert!(
            marker_contents.contains("RELAUNCHED"),
            "target was not relaunched.\nLog:\n{}",
            helper_log
        );
        assert!(
            !staging_dir.exists(),
            "staging dir should be cleaned up.\nLog:\n{}",
            helper_log
        );
    }
}
