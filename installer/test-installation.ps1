param([string]$Installer, [string]$Binary)

$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ('Drive Analyzer setup test ' + [Guid]::NewGuid())
$repo = Split-Path -Parent $PSScriptRoot
$installerSource = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'llms-drive-analyzer.iss') -Raw
$taskSection = [regex]::Match($installerSource, '(?ims)^\[Tasks\]\s*\r?\n(?<body>.*?)(?=^\[|\z)').Groups['body'].Value
$wizardClients = @(
    foreach ($task in [regex]::Matches($taskSection, '(?im)^\s*Name\s*:\s*"mcp_([^"]+)"')) {
        $task.Groups[1].Value.Replace('_', '-')
    }
)
if (!$wizardClients.Count) { throw 'No MCP client tasks found in the installer.' }
$originalEnvironment = @{}
foreach ($name in @('USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'CODEX_HOME')) {
    $originalEnvironment[$name] = [Environment]::GetEnvironmentVariable($name)
}

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Run-Setup([string]$Program, [string[]]$Arguments, [bool]$ExpectFailure = $false) {
    $result = Start-Process -FilePath $Program -ArgumentList $Arguments -Wait -PassThru -WindowStyle Hidden
    Assert-True (($result.ExitCode -ne 0) -eq $ExpectFailure) "$Program exited with unexpected code $($result.ExitCode)"
}

try {
    if ($Installer) {
        $environmentKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        if (-not $environmentKey) { throw 'The test account needs an Environment registry key.' }
        $originalPath = $environmentKey.GetValue('Path', $null, 'DoNotExpandEnvironmentNames')
        $pathKind = if ($null -eq $originalPath) { 'ExpandString' } else { $environmentKey.GetValueKind('Path') }
    }
    foreach ($type in @('compact', 'full')) {
        $destination = Join-Path $root $type
        $plugin = Join-Path $destination 'plugin'
        $sentinel = Join-Path $destination 'keep.txt'
        New-Item -ItemType Directory -Path $destination | Out-Null
        [IO.File]::WriteAllText($sentinel, 'user data')
        $env:USERPROFILE = Join-Path $root "$type-profile"
        $env:APPDATA = Join-Path $env:USERPROFILE 'Roaming'
        $env:LOCALAPPDATA = Join-Path $env:USERPROFILE 'Local'
        $env:CODEX_HOME = Join-Path $env:USERPROFILE 'Codex Custom Home'
        $codex = Join-Path $env:CODEX_HOME 'config.toml'
        $antigravity = Join-Path $env:USERPROFILE '.gemini\config\mcp_config.json'
        $claudeCode = Join-Path $env:USERPROFILE '.claude.json'
        $codexOriginal = "# Keep this comment`r`n[mcp_servers.existing]`r`ncommand = 'keep'`r`n"

        if ($Installer) {
            $prefix = "${destination}Tools"
            $baseline = "%SystemRoot%;$prefix;;"
            if ($type -eq 'full') { $baseline += ";$destination" }
            $environmentKey.SetValue('Path', $baseline, 'ExpandString')
            $tasks = 'addtopath'
            if ($type -eq 'full') {
                $tasks += ',mcp_codex,mcp_antigravity,mcp_claude_code'
                New-Item -ItemType Directory -Path $env:CODEX_HOME | Out-Null
                [IO.File]::WriteAllText($codex, $codexOriginal)
            }
            $setupArgs = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-',
                '/NOICONS', "/TASKS=$tasks", "/TYPE=$type")
            $unowned = Join-Path $root 'Existing installation files'
            if (-not (Test-Path -LiteralPath $unowned)) {
                New-Item -ItemType Directory -Path $unowned | Out-Null
                [IO.File]::WriteAllText((Join-Path $unowned 'llms-drive-analyzer.exe'), 'unowned binary')
            }
            Run-Setup $Installer ($setupArgs + "/DIR=`"$unowned`"") $true
            Assert-True ([IO.File]::ReadAllText((Join-Path $unowned 'llms-drive-analyzer.exe')) -eq 'unowned binary') 'Setup overwrote a binary it did not install'
            Run-Setup $Installer ($setupArgs + "/DIR=`"$destination`"")
            $expectedPath = if ($type -eq 'compact') { "$baseline;$destination" } else { $baseline }
            Assert-True ($environmentKey.GetValue('Path', $null, 'DoNotExpandEnvironmentNames') -ceq $expectedPath) 'Setup changed a preexisting PATH entry or missed its own'
            Run-Setup $Installer ($setupArgs + "/DIR=`"$destination`"")
            Assert-True ($environmentKey.GetValue('Path', $null, 'DoNotExpandEnvironmentNames') -ceq $expectedPath) 'Reinstall duplicated the PATH entry'
            $environmentKey.SetValue('Path', "$expectedPath;C:\ToolsAddedLater", 'ExpandString')
        } else {
            New-Item -ItemType Directory -Path $plugin | Out-Null
            Copy-Item -LiteralPath (Join-Path $repo 'plugin\install-windows.ps1') -Destination $plugin
            if ($type -eq 'full') {
                Get-ChildItem -LiteralPath (Join-Path $repo 'plugin') -Force |
                    Where-Object Name -ne 'install-windows.ps1' |
                    Copy-Item -Destination $plugin -Recurse
            }
            $fixtureExe = Join-Path $destination 'llms-drive-analyzer.exe'
            if ($Binary) { Copy-Item -LiteralPath $Binary -Destination $fixtureExe }
            else { New-Item -ItemType File -Path $fixtureExe | Out-Null }
        }

        $exe = Join-Path $destination 'llms-drive-analyzer.exe'
        $script = Join-Path $plugin 'install-windows.ps1'
        Assert-True (Test-Path -LiteralPath $exe) "Missing binary ($type)"
        Assert-True ((Test-Path -LiteralPath (Join-Path $plugin '.claude-plugin\plugin.json')) -eq ($type -eq 'full')) "Unexpected plugin contents ($type)"
        $pluginSentinel = Join-Path $plugin 'user-notes.txt'
        [IO.File]::WriteAllText($pluginSentinel, 'keep plugin notes')

        if ($type -eq 'full') {
            if ($Installer) {
                Assert-True ((Get-Content -LiteralPath $antigravity -Raw | ConvertFrom-Json).mcpServers.'llms-drive-analyzer'.command -ceq $exe) 'Wizard did not configure Antigravity'
                Assert-True ((Get-Content -LiteralPath $claudeCode -Raw | ConvertFrom-Json).mcpServers.'llms-drive-analyzer'.command -ceq $exe) 'Wizard did not configure Claude Code'
                Assert-True (-not (Test-Path -LiteralPath (Join-Path $env:APPDATA 'Claude\claude_desktop_config.json'))) 'Wizard configured a client that was not selected'
            } else {
                $clients = 'antigravity,claude-code'
                if ($Binary) {
                    New-Item -ItemType Directory -Path $env:CODEX_HOME | Out-Null
                    [IO.File]::WriteAllText($codex, $codexOriginal)
                    $clients += ',codex'
                }
                & $script -Targets $clients
                Assert-True ((Get-Content -LiteralPath $antigravity -Raw | ConvertFrom-Json).mcpServers.'llms-drive-analyzer'.command -ceq $exe) 'Antigravity launch command is incorrect'
                Assert-True ((Get-Content -LiteralPath $claudeCode -Raw | ConvertFrom-Json).mcpServers.'llms-drive-analyzer'.command -ceq $exe) 'Claude Code launch command is incorrect'
            }
            if ($Installer -or $Binary) {
                $toml = [IO.File]::ReadAllText($codex)
                Assert-True ($toml.Contains('[mcp_servers.llms-drive-analyzer]') -and $toml.Contains('# Keep this comment')) 'Setup did not configure Codex or lost its comment'
            }
            $cursor = Join-Path $env:USERPROFILE '.cursor\mcp.json'
            $vsCode = Join-Path $env:APPDATA 'Code\User\mcp.json'
            $zed = Join-Path $env:APPDATA 'Zed\settings.json'
            $gemini = Join-Path $env:USERPROFILE '.gemini\config\plugins\llms-drive-analyzer'
            $claude = Join-Path $env:USERPROFILE '.claude\plugins\llms-drive-analyzer'
            foreach ($file in @($cursor, $vsCode, $zed)) {
                New-Item -ItemType Directory -Path (Split-Path -Parent $file) -Force | Out-Null
            }
            New-Item -ItemType Directory -Path $gemini | Out-Null
            $geminiFile = Join-Path $gemini 'plugin.json'
            [IO.File]::WriteAllText($geminiFile, 'existing plugin')
            $cursorOriginal = "{ `"mcpServers`": { `"other`": { `"command`": `"keep`" } } }`r`n"
            [IO.File]::WriteAllText($cursor, $cursorOriginal)
            $vsCodeOriginal = '{"servers":{"llms-drive-analyzer":{"command":"preexisting"}}}'
            [IO.File]::WriteAllText($vsCode, $vsCodeOriginal)
            [IO.File]::WriteAllText($zed, '{"theme":"original"}')

            # Exercise every wizard client against the real dispatcher. Codex
            # requires a real application binary and is exercised above.
            $clients = @($wizardClients | Where-Object { $_ -ne 'codex' })
            $clients += 'antigravity-plugin', 'claude-plugin'
            & $script -Targets ($clients -join ',')
            & $script -Targets '1,2,3,4,5,7'
            $cursorConfig = Get-Content -LiteralPath $cursor -Raw | ConvertFrom-Json
            Assert-True ($cursorConfig.mcpServers.'llms-drive-analyzer'.command -ceq $exe) 'MCP did not reference installed binary'
            Assert-True ($cursorConfig.mcpServers.other.command -eq 'keep') 'An unrelated MCP entry changed'
            Assert-True ([IO.File]::ReadAllText($vsCode) -ceq $vsCodeOriginal) 'A preexisting MCP entry was overwritten'
            $editedZed = '{"theme":"user changed","context_servers":{"llms-drive-analyzer":{"command":"user managed"}}}'
            [IO.File]::WriteAllText($zed, $editedZed)
            $claudeSentinel = Join-Path $claude 'user-extension.txt'
            [IO.File]::WriteAllText($claudeSentinel, 'user extension')
            $editedSkill = Join-Path $claude 'skills\llms-drive-audit\SKILL.md'
            [IO.File]::WriteAllText($editedSkill, 'user edits')
        }

        if ($Installer) {
            Run-Setup (Join-Path $destination 'unins000.exe') @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
            Assert-True (-not (Test-Path -LiteralPath $exe)) 'Uninstaller left the binary behind'
            Assert-True ($environmentKey.GetValue('Path', $null, 'DoNotExpandEnvironmentNames') -ceq "$baseline;C:\ToolsAddedLater") 'Uninstall changed an unrelated or preexisting PATH entry'
            Assert-True ($environmentKey.GetValueKind('Path') -eq 'ExpandString') 'Uninstall changed the PATH registry type'
        } else {
            & $script -Action Uninstall
            & $script -Action Uninstall
        }

        Assert-True ([IO.File]::ReadAllText($sentinel) -eq 'user data') 'User file in the application folder was removed'
        Assert-True ([IO.File]::ReadAllText($pluginSentinel) -eq 'keep plugin notes') 'User file in the plugin folder was removed'
        if ($type -eq 'full') {
            if ($Installer -or $Binary) {
                Assert-True ([IO.File]::ReadAllText($codex) -ceq $codexOriginal) 'Uninstall did not restore Codex TOML'
            }
            Assert-True (-not (Test-Path -LiteralPath $antigravity)) 'Uninstall left the generated Antigravity registration'
            Assert-True (-not (Test-Path -LiteralPath $claudeCode)) 'Uninstall left the generated Claude Code registration'
            Assert-True ([IO.File]::ReadAllText($cursor) -ceq $cursorOriginal) 'The original MCP config was not restored byte for byte'
            Assert-True ([IO.File]::ReadAllText($vsCode) -ceq $vsCodeOriginal) 'Uninstall modified a preexisting MCP entry'
            Assert-True ([IO.File]::ReadAllText($zed) -ceq $editedZed) 'Uninstall modified a user-edited configuration'
            Assert-True ([IO.File]::ReadAllText($geminiFile) -eq 'existing plugin') 'Uninstall modified an existing plugin'
            Assert-True ([IO.File]::ReadAllText($claudeSentinel) -eq 'user extension') 'Uninstall removed user files from the installed IDE plugin'
            Assert-True ([IO.File]::ReadAllText($editedSkill) -eq 'user edits') 'Uninstall removed a modified plugin file'
            Assert-True (-not (Test-Path -LiteralPath (Join-Path $claude 'plugin.json'))) 'Uninstall left an unchanged file it created'
            Assert-True (-not (Test-Path -LiteralPath (Join-Path $env:USERPROFILE '.codeium'))) 'Uninstall left empty IDE directories it created'
        }
    }
    Write-Host 'Installer ownership checks passed.'
} finally {
    if ($environmentKey) {
        if ($null -eq $originalPath) { $environmentKey.DeleteValue('Path', $false) }
        else { $environmentKey.SetValue('Path', $originalPath, $pathKind) }
        $environmentKey.Dispose()
    }
    foreach ($name in $originalEnvironment.Keys) {
        [Environment]::SetEnvironmentVariable($name, $originalEnvironment[$name])
    }
    if ([IO.Directory]::Exists($root)) { [IO.Directory]::Delete($root, $true) }
}
