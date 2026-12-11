<#
.SYNOPSIS
  Interactive Windows Installer for LLMs Drive Analyzer (Binary + Multi-IDE Plugin / MCP).
  Supports custom binary install directory, optional User PATH registration, and multi-select
  installation across Antigravity/Gemini, Claude Code, Cursor, Windsurf, VS Code/Copilot,
  Claude Desktop, and Zed — with safe JSON merging and automatic .bak backups.
#>
$ErrorActionPreference = "Stop"

Write-Host "====================================================" -ForegroundColor Cyan
Write-Host "  LLMs Drive Analyzer - Windows Interactive Installer" -ForegroundColor Cyan
Write-Host "====================================================`n"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$sourceExe = Join-Path $scriptDir "llms-drive-analyzer.exe"
if (-not (Test-Path $sourceExe)) {
    Write-Error "llms-drive-analyzer.exe not found next to install-windows.ps1."
    exit 1
}

# 1. Choose custom binary install path
$defaultDir = Join-Path $env:LOCALAPPDATA "Programs\llms-drive-analyzer"
$customDir = Read-Host "Install directory for llms-drive-analyzer.exe [Enter = $defaultDir]"
$installDir = if ([string]::IsNullOrWhiteSpace($customDir)) { $defaultDir } else { $customDir.Trim() }
New-Item -ItemType Directory -Force -Path $installDir | Out-Null

$targetExe = Join-Path $installDir "llms-drive-analyzer.exe"
Copy-Item -Force $sourceExe $targetExe
$exePosix = $targetExe.Replace('\', '/')
Write-Host "[OK] Installed binary to: $targetExe" -ForegroundColor Green

# 2. Optional User PATH registration
$addPath = Read-Host "Add '$installDir' to your User PATH? (Y/n)"
if ([string]::IsNullOrWhiteSpace($addPath) -or $addPath -match '^[Yy]') {
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($userPath -notlike "*$installDir*") {
        $newPath = if ([string]::IsNullOrWhiteSpace($userPath)) { $installDir } else { "$userPath;$installDir" }
        [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
        Write-Host "[OK] Added to User PATH (restart terminals to take effect)." -ForegroundColor Green
    } else {
        Write-Host "[OK] Already present in User PATH." -ForegroundColor DarkGray
    }
}

# Helper: safe JSON merge with .bak backup (compatible with Windows PowerShell 5.1 and PowerShell 7+)
function Merge-McpJson {
    param(
        [string]$FilePath,
        [string]$RootKey,
        [hashtable]$ServerEntry
    )
    $parent = Split-Path -Parent $FilePath
    New-Item -ItemType Directory -Force -Path $parent | Out-Null

    $root = [PSCustomObject]@{}
    if (Test-Path $FilePath) {
        Copy-Item -Force $FilePath "$FilePath.bak"
        $raw = Get-Content -Raw $FilePath
        if (-not [string]::IsNullOrWhiteSpace($raw)) {
            $parsed = $raw | ConvertFrom-Json
            if ($null -ne $parsed) { $root = $parsed }
        }
    }
    if (-not ($root.PSObject.Properties.Name -contains $RootKey) -or $null -eq $root.$RootKey) {
        $root | Add-Member -NotePropertyName $RootKey -NotePropertyValue ([PSCustomObject]@{}) -Force
    }
    $root.$RootKey | Add-Member -NotePropertyName "llms-drive-analyzer" -NotePropertyValue ([PSCustomObject]$ServerEntry) -Force
    $root | ConvertTo-Json -Depth 10 | Set-Content -Path $FilePath -Encoding utf8
    Write-Host "[OK] Updated $FilePath (backup at .bak)" -ForegroundColor Green
}

function Copy-FullPlugin {
    param([string]$DestDir)
    New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
    foreach ($item in @("plugin.json", ".claude-plugin", "rules", "skills", "INSTALL.md")) {
        $src = Join-Path $scriptDir $item
        if (Test-Path $src) {
            Copy-Item -Recurse -Force $src $DestDir
        }
    }
    $mcpObj = @{
        mcpServers = @{
            "llms-drive-analyzer" = @{
                command = $exePosix
                args = @("mcp")
            }
        }
    }
    $mcpObj | ConvertTo-Json -Depth 6 | Set-Content -Path (Join-Path $DestDir "mcp_config.json") -Encoding utf8
    Write-Host "[OK] Installed full plugin (MCP + Rules + Skills) to: $DestDir" -ForegroundColor Green
}

# 3. Multi-select target IDEs / Harnesses / Agents
Write-Host "`nSelect where to install the Plugin / MCP (comma-separated numbers, e.g. 1,3,5 or 'all' or 'none'):" -ForegroundColor Yellow
Write-Host "  1) Antigravity / Gemini CLI   (Full Plugin: MCP + Rules + Skill)"
Write-Host "  2) Claude Code                (Full Plugin: MCP + Rules + Skill)"
Write-Host "  3) Cursor                     (Global MCP: ~/.cursor/mcp.json)"
Write-Host "  4) Windsurf                   (Global MCP: ~/.codeium/windsurf/mcp_config.json)"
Write-Host "  5) VS Code / GitHub Copilot   (Global MCP: %APPDATA%\Code\User\mcp.json)"
Write-Host "  6) Claude Desktop             (Global MCP: %APPDATA%\Claude\claude_desktop_config.json)"
Write-Host "  7) Zed                        (Global MCP: %APPDATA%\Zed\settings.json)"

$selection = Read-Host "`nTargets"
if ($selection -eq "all") { $choices = @("1","2","3","4","5","6","7") }
elseif ($selection -eq "none" -or [string]::IsNullOrWhiteSpace($selection)) { $choices = @() }
else { $choices = $selection.Split(',') | ForEach-Object { $_.Trim() } }

$stdEntry = @{ command = $exePosix; args = @("mcp") }
$zedEntry = @{ command = @{ path = $exePosix; args = @("mcp") } }

foreach ($c in $choices) {
    switch ($c) {
        "1" { Copy-FullPlugin (Join-Path $env:USERPROFILE ".gemini\config\plugins\llms-drive-analyzer") }
        "2" { Copy-FullPlugin (Join-Path $env:USERPROFILE ".claude\plugins\llms-drive-analyzer") }
        "3" { Merge-McpJson (Join-Path $env:USERPROFILE ".cursor\mcp.json") "mcpServers" $stdEntry }
        "4" { Merge-McpJson (Join-Path $env:USERPROFILE ".codeium\windsurf\mcp_config.json") "mcpServers" $stdEntry }
        "5" { Merge-McpJson (Join-Path $env:APPDATA "Code\User\mcp.json") "servers" $stdEntry }
        "6" { Merge-McpJson (Join-Path $env:APPDATA "Claude\claude_desktop_config.json") "mcpServers" $stdEntry }
        "7" { Merge-McpJson (Join-Path $env:APPDATA "Zed\settings.json") "context_servers" $zedEntry }
        default { Write-Host "[SKIP] Unknown option: $c" -ForegroundColor DarkYellow }
    }
}

Write-Host "`nInstallation complete! Restart your selected IDE/agent to activate the MCP/Plugin." -ForegroundColor Cyan
