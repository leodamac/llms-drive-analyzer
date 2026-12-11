[CmdletBinding()]
param(
    [ValidateSet('Configure', 'AddPath', 'Uninstall')]
    [string]$Action = 'Configure',
    [string]$Targets
)

$ErrorActionPreference = 'Stop'
$installDir = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $installDir 'llms-drive-analyzer.exe'
$pluginDir = $PSScriptRoot
$utf8 = New-Object System.Text.UTF8Encoding($false, $true)

function Get-Hash([byte[]]$Bytes) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [Convert]::ToBase64String($sha.ComputeHash($Bytes)) }
    finally { $sha.Dispose() }
}

function Assert-RegularPath([string]$Path) {
    for ($current = $Path; $current; $current = Split-Path -Parent $current) {
        $item = Get-Item -Force -LiteralPath $current -ErrorAction SilentlyContinue
        if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Skipping redirected path: $current"
        }
    }
}

function Write-Atomic([string]$Path, [byte[]]$Bytes, [string]$ExpectedHash) {
    Assert-RegularPath $Path
    $temporary = Join-Path (Split-Path -Parent $Path) ([Guid]::NewGuid().ToString('N') + '.tmp')
    try {
        [IO.File]::WriteAllBytes($temporary, $Bytes)
        if ($ExpectedHash) {
            if ((Get-Hash ([IO.File]::ReadAllBytes($Path))) -cne $ExpectedHash) {
                throw "File changed while configuring: $Path"
            }
            [IO.File]::Replace($temporary, $Path, [NullString]::Value, $true)
        } else {
            [IO.File]::Move($temporary, $Path)
        }
    } finally {
        [IO.File]::Delete($temporary)
    }
}

$stateDir = Join-Path $env:LOCALAPPDATA 'llms-drive-analyzer\installer'
$installId = (Get-Hash ($utf8.GetBytes($installDir.ToUpperInvariant()))).Replace('/', '_').Replace('+', '-')
$statePath = Join-Path $stateDir "$installId.json"
$state = [PSCustomObject]@{ pathAdded = $false; files = @(); directories = @() }

function Save-State {
    Assert-RegularPath $statePath
    [IO.Directory]::CreateDirectory($stateDir) | Out-Null
    $previous = if ([IO.File]::Exists($statePath)) { Get-Hash ([IO.File]::ReadAllBytes($statePath)) }
    Write-Atomic $statePath ($utf8.GetBytes(($state | ConvertTo-Json -Depth 6))) $previous
}

function New-OwnedDirectory([string]$Path) {
    Assert-RegularPath $Path
    if ([IO.Directory]::Exists($Path)) { return }
    New-OwnedDirectory (Split-Path -Parent $Path)
    [IO.Directory]::CreateDirectory($Path) | Out-Null
    $state.directories += $Path
    Save-State
}

function Write-OwnedFile([string]$Path, [byte[]]$Bytes, [byte[]]$Original, [bool]$HadOriginal) {
    New-OwnedDirectory (Split-Path -Parent $Path)
    $entry = [PSCustomObject]@{
        path = $Path
        hash = Get-Hash $Bytes
        original = if ($HadOriginal) { [Convert]::ToBase64String($Original) } else { $null }
    }
    $state.files += $entry
    Save-State
    $previous = if ($HadOriginal) { Get-Hash $Original }
    Write-Atomic $Path $Bytes $previous
}

function Merge-McpJson([string]$Path, [string]$RootKey, [hashtable]$Server) {
    Assert-RegularPath $Path
    $exists = [IO.File]::Exists($Path)
    $original = $null
    $root = [PSCustomObject]@{}
    if ($exists) {
        $original = [IO.File]::ReadAllBytes($Path)
        $root = $utf8.GetString($original).TrimStart([char]0xFEFF) | ConvertFrom-Json
        if ($root -isnot [PSCustomObject]) { throw "Expected a JSON object in $Path" }
    }
    if (-not $root.PSObject.Properties[$RootKey]) {
        $root | Add-Member -NotePropertyName $RootKey -NotePropertyValue ([PSCustomObject]@{})
    }
    if ($root.$RootKey -isnot [PSCustomObject]) { throw "Expected a JSON object at $RootKey in $Path" }
    if ($root.$RootKey.PSObject.Properties['llms-drive-analyzer']) {
        Write-Host "Keeping existing MCP entry in $Path"
        return
    }
    $root.$RootKey | Add-Member -NotePropertyName 'llms-drive-analyzer' -NotePropertyValue $Server
    $json = $root | ConvertTo-Json -Depth 100 -WarningAction Stop
    Write-OwnedFile $Path ($utf8.GetBytes($json + [Environment]::NewLine)) $original $exists
}

function Register-Codex {
    $homeDir = if ($env:CODEX_HOME) { $env:CODEX_HOME } else { Join-Path $env:USERPROFILE '.codex' }
    $path = Join-Path ([IO.Path]::GetFullPath($homeDir)) 'config.toml'
    Assert-RegularPath $path
    $exists = [IO.File]::Exists($path)
    [byte[]]$original = if ($exists) { [IO.File]::ReadAllBytes($path) }
    if ($null -eq $original) { $original = [byte[]]@() }
    $temporary = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($temporary) | Out-Null
    $inputFile = Join-Path $temporary 'input.toml'
    $outputFile = Join-Path $temporary 'output.toml'
    try {
        [IO.File]::WriteAllBytes($inputFile, $original)
        $result = Start-Process -FilePath $exe -ArgumentList @(
            'installer-codex-config', "`"$inputFile`"", "`"$outputFile`""
        ) -Wait -PassThru -WindowStyle Hidden
        if ($result.ExitCode -ne 0) { throw "Could not read Codex configuration: $path" }
        if ([IO.File]::Exists($outputFile)) {
            Write-OwnedFile $path ([IO.File]::ReadAllBytes($outputFile)) $original $exists
        } else {
            Write-Host "Keeping existing MCP entry in $path"
        }
    } finally {
        [IO.File]::Delete($inputFile)
        [IO.File]::Delete($outputFile)
        [IO.Directory]::Delete($temporary)
    }
}

function Copy-FullPlugin([string]$Destination) {
    Assert-RegularPath $Destination
    if (Test-Path -LiteralPath $Destination) {
        Write-Host "Keeping existing plugin folder: $Destination"
        return
    }
    foreach ($relative in @('plugin.json', '.claude-plugin\plugin.json', 'rules\AGENTS.md',
        'skills\llms-drive-audit\SKILL.md', 'skills\llms-drive-audit\references\doctor-rules.md', 'INSTALL.md')) {
        $bytes = [IO.File]::ReadAllBytes((Join-Path $pluginDir $relative))
        Write-OwnedFile (Join-Path $Destination $relative) $bytes $null $false
    }
    Merge-McpJson (Join-Path $Destination 'mcp_config.json') 'mcpServers' @{ command = $exe; args = @('mcp') }
}

function Update-UserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    if (-not $key) { $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment') }
    try {
        $raw = $key.GetValue('Path', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $kind = if ($null -eq $raw) { [Microsoft.Win32.RegistryValueKind]::ExpandString } else { $key.GetValueKind('Path') }
        if ($null -ne $raw -and $raw -isnot [string]) { throw 'User PATH is not a string.' }
        $parts = if ($raw) { @($raw.Split(';')) }
        $matches = @($parts | Where-Object { $_ -and $_.TrimEnd('\') -ieq $installDir.TrimEnd('\') })

        if ($Action -eq 'AddPath') {
            if ($installDir -match '[;%]') { throw 'The installation directory cannot be represented literally in User PATH.' }
            if ($matches.Count) { return }
            $state.pathAdded = $true
            $state | Add-Member -NotePropertyName pathWasAbsent -NotePropertyValue ($null -eq $raw) -Force
            Save-State
            $value = if ($raw) { "$raw;$installDir" } else { $installDir }
            $key.SetValue('Path', $value, $kind)
        } elseif ($state.pathAdded -and $matches.Count -eq 1 -and $matches[0] -ceq $installDir) {
            $remaining = @($parts | Where-Object { $_ -cne $installDir }) -join ';'
            if ($state.pathWasAbsent -and $parts.Count -eq 1) {
                $key.DeleteValue('Path', $false)
            } else {
                $key.SetValue('Path', $remaining, $kind)
            }
        }
    } finally { $key.Dispose() }
}

$mutex = New-Object System.Threading.Mutex($false, "Local\LLMsDriveAnalyzerInstaller-$installId")
$locked = $false
try {
    try { $locked = $mutex.WaitOne(0) }
    catch [System.Threading.AbandonedMutexException] { $locked = $true }
    if (-not $locked) { throw 'Another Drive Analyzer setup operation is in progress.' }

    Assert-RegularPath $statePath
    if ([IO.File]::Exists($statePath)) {
        $state = [IO.File]::ReadAllText($statePath, $utf8) | ConvertFrom-Json
    }

    switch ($Action) {
        'AddPath' { Update-UserPath }
        'Uninstall' {
            if (-not [IO.File]::Exists($statePath)) { break }
            if ($state.pathAdded) { Update-UserPath }
            foreach ($entry in $state.files) {
                try {
                    Assert-RegularPath $entry.path
                    if (-not [IO.File]::Exists($entry.path)) { continue }
                    if ((Get-Hash ([IO.File]::ReadAllBytes($entry.path))) -cne $entry.hash) {
                        Write-Warning "Keeping modified file: $($entry.path)"
                    } elseif ($null -ne $entry.original) {
                        Write-Atomic $entry.path ([Convert]::FromBase64String($entry.original)) $entry.hash
                    } else {
                        [IO.File]::Delete($entry.path)
                    }
                } catch { Write-Warning $_ }
            }
            foreach ($directory in ($state.directories | Sort-Object Length -Descending)) {
                try {
                    Assert-RegularPath $directory
                    if ([IO.Directory]::Exists($directory) -and -not (Get-ChildItem -LiteralPath $directory -Force | Select-Object -First 1)) {
                        [IO.Directory]::Delete($directory)
                    }
                } catch { Write-Warning $_ }
            }
            [IO.File]::Delete($statePath)
            if (-not (Get-ChildItem -LiteralPath $stateDir -Force | Select-Object -First 1)) {
                [IO.Directory]::Delete($stateDir)
            }
        }
        'Configure' {
            if (-not [IO.File]::Exists($exe)) { throw "Application not found at $exe" }
            if (-not $PSBoundParameters.ContainsKey('Targets')) {
                Write-Host 'codex, antigravity, claude-code, cursor, windsurf, vscode, claude-desktop, zed'
                Write-Host 'Optional full plugin: antigravity-plugin or claude-plugin'
                $Targets = Read-Host 'Clients (comma-separated, or leave blank to exit)'
            }
            $server = @{ command = $exe; args = @('mcp') }
            $jsonTargets = @{
                'antigravity' = @($env:USERPROFILE, '.gemini\config\mcp_config.json', 'mcpServers')
                'claude-code' = @($env:USERPROFILE, '.claude.json', 'mcpServers')
                'cursor' = @($env:USERPROFILE, '.cursor\mcp.json', 'mcpServers')
                'windsurf' = @($env:USERPROFILE, '.codeium\windsurf\mcp_config.json', 'mcpServers')
                'vscode' = @($env:APPDATA, 'Code\User\mcp.json', 'servers')
                'claude-desktop' = @($env:APPDATA, 'Claude\claude_desktop_config.json', 'mcpServers')
                'zed' = @($env:APPDATA, 'Zed\settings.json', 'context_servers')
            }
            $legacy = @('antigravity-plugin', 'claude-plugin', 'cursor', 'windsurf', 'vscode', 'claude-desktop', 'zed')
            $failed = $false
            foreach ($choice in ($Targets -split ',' | ForEach-Object { $_.Trim() } | Select-Object -Unique)) {
                try {
                    $client = if ($choice -match '^[1-7]$') { $legacy[[int]$choice - 1] } else { $choice }
                    if ($jsonTargets.ContainsKey($client)) {
                        $base, $relative, $key = $jsonTargets[$client]
                        $entry = if ($client -eq 'zed') { @{ command = @{ path = $exe; args = @('mcp') } } } else { $server }
                        Merge-McpJson (Join-Path $base $relative) $key $entry
                        continue
                    }
                    switch ($client) {
                        'codex' { Register-Codex }
                        'antigravity-plugin' { Copy-FullPlugin (Join-Path $env:USERPROFILE '.gemini\config\plugins\llms-drive-analyzer') }
                        'claude-plugin' { Copy-FullPlugin (Join-Path $env:USERPROFILE '.claude\plugins\llms-drive-analyzer') }
                        '' { }
                        default { throw "Unknown client: $choice" }
                    }
                } catch {
                    Write-Warning $_
                    $failed = $true
                }
            }
            if ($failed) { throw 'Some selected clients could not be configured.' }
        }
    }
} finally {
    if ($locked) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}
