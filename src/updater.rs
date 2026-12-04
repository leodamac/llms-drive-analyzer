//! GitHub Releases auto-updater: checks latest release, verifies SHA-256,
//! stages replacement binary, and triggers a clean self-replace & restart.

use crate::platform::strip_win_long_path;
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

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/rimacias/drive-analyzer/releases/latest";
const WINDOWS_ZIP_ASSET_NAME: &str = "drive-analyzer-windows-x64.zip";
const CHECKSUMS_ASSET_NAME: &str = "SHA256SUMS.txt";
const UPDATE_PREFS_FILE: &str = "update_prefs.json";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub name: String,
    pub body: String,
    pub html_url: String,
    pub published_at: String,
    pub zip_download_url: Option<String>,
    pub zip_size: u64,
    pub checksums_download_url: Option<String>,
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
    u.starts_with("https://github.com/")
        || u.starts_with("https://objects.githubusercontent.com/")
        || u.starts_with("https://release-assets.githubusercontent.com/")
        || u.starts_with("https://api.github.com/")
}

/// Parse a `SHA256SUMS.txt` file and return the lowercase 64-char hex digest for `asset_name`.
pub fn parse_sha256_for_asset(sums_content: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.trim();
    for line in sums_content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let rest = parts.next()?.trim().trim_start_matches('*').trim();
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let file_match = rest == target
            || Path::new(rest)
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n == target)
                .unwrap_or(false);
        if file_match {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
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

    let mut zip_download_url = None;
    let mut zip_size = 0u64;
    let mut checksums_download_url = None;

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
            if asset_name == WINDOWS_ZIP_ASSET_NAME {
                zip_download_url = Some(dl_url.to_string());
                zip_size = asset["size"].as_u64().unwrap_or(0);
            } else if asset_name == CHECKSUMS_ASSET_NAME {
                checksums_download_url = Some(dl_url.to_string());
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
        zip_download_url,
        zip_size,
        checksums_download_url,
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

fn extract_zip_archive(zip_path: &Path, dest_dir: &Path) -> Result<()> {
    let zip_q = ps_single_quote(&zip_path.to_string_lossy());
    let dest_q = ps_single_quote(&dest_dir.to_string_lossy());
    let script = format!(
        "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
        zip_q, dest_q
    );
    let output = hidden_command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("Failed to invoke powershell.exe for Expand-Archive")?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        bail!("Failed to extract update archive: {}", err.trim());
    }
    Ok(())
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

/// Download, verify SHA-256, extract, and launch a detached helper that replaces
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
    let zip_url = release
        .zip_download_url
        .as_deref()
        .filter(|u| is_trusted_github_url(u))
        .ok_or_else(|| {
            anyhow!(
                "Release {} does not contain a valid {} asset.",
                release.tag_name,
                WINDOWS_ZIP_ASSET_NAME
            )
        })?;

    let raw_exe = std::env::current_exe().context("Could not determine current executable path")?;
    let cur_exe = PathBuf::from(strip_win_long_path(&raw_exe.to_string_lossy()));
    let exe_dir = cur_exe
        .parent()
        .ok_or_else(|| anyhow!("Executable has no parent folder"))?;
    check_dir_writable(exe_dir)?;

    let pid = std::process::id();
    let staging_dir = std::env::temp_dir().join(format!(
        "drive-analyzer-update-{}-{}",
        release.version, pid
    ));
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    fs::create_dir_all(&staging_dir).context("Failed to create temporary update folder")?;

    let zip_path = staging_dir.join(WINDOWS_ZIP_ASSET_NAME);
    set_install_progress(
        state,
        "downloading",
        &format!("Downloading v{} ({})...", release.version, WINDOWS_ZIP_ASSET_NAME),
    );
    curl_download_file(zip_url, &zip_path, 180)?;

    if let Some(sums_url) = release
        .checksums_download_url
        .as_deref()
        .filter(|u| is_trusted_github_url(u))
    {
        set_install_progress(state, "verifying", "Verifying SHA-256 checksum...");
        let sums_text = curl_get_text(sums_url, 20)?;
        let expected = parse_sha256_for_asset(&sums_text, WINDOWS_ZIP_ASSET_NAME).ok_or_else(|| {
            anyhow!(
                "Could not find {} checksum in {}",
                WINDOWS_ZIP_ASSET_NAME,
                CHECKSUMS_ASSET_NAME
            )
        })?;
        let actual = compute_file_sha256(&zip_path)?;
        if actual != expected {
            bail!(
                "SHA-256 mismatch for {} (expected {}, got {})",
                WINDOWS_ZIP_ASSET_NAME,
                expected,
                actual
            );
        }
    }

    set_install_progress(state, "extracting", "Extracting update archive...");
    let extracted_dir = staging_dir.join("extracted");
    fs::create_dir_all(&extracted_dir)?;
    extract_zip_archive(&zip_path, &extracted_dir)?;

    let new_exe = extracted_dir.join("drive-analyzer.exe");
    let new_meta = fs::metadata(&new_exe).with_context(|| {
        format!(
            "Extracted archive did not contain drive-analyzer.exe at {}",
            new_exe.display()
        )
    })?;
    if new_meta.len() < 100 * 1024 {
        bail!("Extracted executable looks invalid (too small: {} bytes)", new_meta.len());
    }

    set_install_progress(state, "launching", "Launching installer helper...");
    let new_readme = extracted_dir.join("README.md");
    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    let args_json = serde_json::to_string(&cli_args)?;

    let script_path = staging_dir.join("apply_update.ps1");
    let ps_script = r#"param(
    [int]$OldPid,
    [string]$SourceExe,
    [string]$TargetExe,
    [string]$SourceReadme,
    [string]$StagingDir,
    [string]$ArgsJson
)

$ErrorActionPreference = "Stop"

try {
    Wait-Process -Id $OldPid -Timeout 30 -ErrorAction SilentlyContinue
} catch {}

$bak = "$TargetExe.bak"
$replaced = $false
for ($i = 0; $i -lt 20; $i++) {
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
        if ((-not (Test-Path -LiteralPath $TargetExe)) -and (Test-Path -LiteralPath $bak)) {
            try { Move-Item -LiteralPath $bak -Destination $TargetExe -Force } catch {}
        }
        Start-Sleep -Milliseconds 250
    }
}

if (-not $replaced) {
    exit 1
}

try {
    $targetDir = Split-Path -Parent $TargetExe
    $targetReadme = Join-Path $targetDir "README.md"
    if ((Test-Path -LiteralPath $SourceReadme) -and (Test-Path -LiteralPath $targetReadme)) {
        Copy-Item -LiteralPath $SourceReadme -Destination $targetReadme -Force -ErrorAction SilentlyContinue
    }
} catch {}

$cliArgs = @()
if ($ArgsJson -and $ArgsJson.Trim() -ne "[]") {
    try {
        $parsed = ConvertFrom-Json -InputObject $ArgsJson
        if ($parsed -is [System.Array]) {
            $cliArgs = [string[]]$parsed
        } elseif ($null -ne $parsed) {
            $cliArgs = @([string]$parsed)
        }
    } catch {}
}

if ($cliArgs.Count -gt 0) {
    Start-Process -FilePath $TargetExe -ArgumentList $cliArgs
} else {
    Start-Process -FilePath $TargetExe
}

Start-Sleep -Milliseconds 400
Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $StagingDir -Recurse -Force -ErrorAction SilentlyContinue
"#;
    fs::write(&script_path, ps_script).context("Failed to write update helper script")?;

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
        .arg(pid.to_string())
        .arg("-SourceExe")
        .arg(&new_exe)
        .arg("-TargetExe")
        .arg(&cur_exe)
        .arg("-SourceReadme")
        .arg(&new_readme)
        .arg("-StagingDir")
        .arg(&staging_dir)
        .arg("-ArgsJson")
        .arg(&args_json)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        spawn_cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    }
    spawn_cmd
        .spawn()
        .context("Failed to start detached update helper")?;

    let mut st = state.lock();
    st.running = false;
    st.stage = "ready_to_restart".to_string();
    st.message = "Restarting Drive Analyzer...".to_string();
    st.ready_to_exit = true;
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
    fn parse_github_release_extracts_zip_and_checksums() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "name": "Drive Analyzer v0.2.0",
            "body": "Added auto-updater",
            "html_url": "https://github.com/rimacias/drive-analyzer/releases/tag/v0.2.0",
            "published_at": "2026-12-04T03:00:00Z",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "drive-analyzer-windows-x64.zip",
                    "size": 1234567,
                    "browser_download_url": "https://github.com/rimacias/drive-analyzer/releases/download/v0.2.0/drive-analyzer-windows-x64.zip"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "size": 98,
                    "browser_download_url": "https://github.com/rimacias/drive-analyzer/releases/download/v0.2.0/SHA256SUMS.txt"
                },
                {
                    "name": "evil.zip",
                    "size": 100,
                    "browser_download_url": "https://evil.example.com/evil.zip"
                }
            ]
        }"#;

        let info = parse_github_release_json(json).expect("valid release JSON should parse");
        assert_eq!(info.tag_name, "v0.2.0");
        assert_eq!(info.version, "0.2.0");
        assert_eq!(info.name, "Drive Analyzer v0.2.0");
        assert_eq!(info.body, "Added auto-updater");
        assert_eq!(info.zip_size, 1_234_567);
        assert!(info.zip_download_url.is_some());
        assert!(info.checksums_download_url.is_some());

        let draft_json = r#"{"tag_name":"v0.2.1","draft":true,"prerelease":false,"html_url":"https://github.com/rimacias/drive-analyzer/releases/tag/v0.2.1"}"#;
        assert!(parse_github_release_json(draft_json).is_err());

        let pre_json = r#"{"tag_name":"v0.2.1-rc1","draft":false,"prerelease":true,"html_url":"https://github.com/rimacias/drive-analyzer/releases/tag/v0.2.1-rc1"}"#;
        assert!(parse_github_release_json(pre_json).is_err());

        let untrusted_html = r#"{"tag_name":"v0.2.1","draft":false,"prerelease":false,"html_url":"https://evil.example.com/release"}"#;
        assert!(parse_github_release_json(untrusted_html).is_err());
    }

    #[test]
    fn parse_sha256_for_asset_matches_standard_and_star_format() {
        let standard = "ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789  drive-analyzer-windows-x64.zip\n";
        assert_eq!(
            parse_sha256_for_asset(standard, WINDOWS_ZIP_ASSET_NAME).as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );

        let star = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *dist/drive-analyzer-windows-x64.zip\n";
        assert_eq!(
            parse_sha256_for_asset(star, WINDOWS_ZIP_ASSET_NAME).as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );

        assert_eq!(parse_sha256_for_asset("short  drive-analyzer-windows-x64.zip", WINDOWS_ZIP_ASSET_NAME), None);
    }

    #[test]
    fn update_prefs_roundtrip_skipped_version() {
        let dir = TempDir::new().unwrap();
        assert_eq!(load_update_prefs(dir.path()).skipped_version, None);

        save_skipped_version(dir.path(), "v0.2.0").unwrap();
        let loaded = load_update_prefs(dir.path());
        assert_eq!(loaded.skipped_version.as_deref(), Some("0.2.0"));
    }
}
