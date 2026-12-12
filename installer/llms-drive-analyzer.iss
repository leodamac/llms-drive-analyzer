#ifndef AppVersion
  #define AppVersion "0.2.0"
#endif
#define AppGuid "{8D6E4A1B-7F2C-4C3B-9F5A-3E1A2B4C5D6E}"

[Setup]
AppId={{#AppGuid}
AppName=LLMs Drive Analyzer
AppVersion={#AppVersion}
AppPublisher=leodamac
AppPublisherURL=https://github.com/leodamac/llms-drive-analyzer
AppSupportURL=https://github.com/leodamac/llms-drive-analyzer/issues
DefaultDirName={localappdata}\Programs\LLMs Drive Analyzer
DefaultGroupName=LLMs Drive Analyzer
DisableDirPage=no
DisableProgramGroupPage=no
AllowNoIcons=yes
PrivilegesRequired=lowest
OutputDir=..\target\release
OutputBaseFilename=llms-drive-analyzer-setup
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\llms-drive-analyzer.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes

[Types]
Name: "full"; Description: "Application and IDE integration (recommended)"
Name: "compact"; Description: "Application only"
Name: "custom"; Description: "Custom installation"; Flags: iscustom

[Components]
Name: "app"; Description: "LLMs Drive Analyzer (desktop app and command-line tools)"; Types: full compact custom; Flags: fixed
Name: "ide"; Description: "IDE integration (MCP configuration, plugin, rules and skill)"; Types: full

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked
Name: "addtopath"; Description: "Add install directory to User &PATH"; GroupDescription: "System Integration:"; Flags: unchecked
Name: "mcp_codex"; Description: "Codex"; GroupDescription: "Register the MCP server in these clients:"; Components: ide; Flags: unchecked
Name: "mcp_antigravity"; Description: "Google Antigravity"; GroupDescription: "Register the MCP server in these clients:"; Components: ide; Flags: unchecked
Name: "mcp_claude_code"; Description: "Claude Code"; GroupDescription: "Register the MCP server in these clients:"; Components: ide; Flags: unchecked
Name: "mcp_claude_desktop"; Description: "Claude Desktop"; GroupDescription: "Register the MCP server in these clients:"; Components: ide; Flags: unchecked
Name: "mcp_cursor"; Description: "Cursor"; GroupDescription: "Register the MCP server in these clients:"; Components: ide; Flags: unchecked
Name: "mcp_windsurf"; Description: "Windsurf"; GroupDescription: "Register the MCP server in these clients:"; Components: ide; Flags: unchecked
Name: "mcp_vscode"; Description: "VS Code / GitHub Copilot"; GroupDescription: "Register the MCP server in these clients:"; Components: ide; Flags: unchecked
Name: "mcp_zed"; Description: "Zed"; GroupDescription: "Register the MCP server in these clients:"; Components: ide; Flags: unchecked

[Files]
Source: "..\target\release\llms-drive-analyzer.exe"; DestDir: "{app}"; Components: app; Flags: ignoreversion
Source: "..\plugin\install-windows.ps1"; DestDir: "{app}\plugin"; Flags: ignoreversion
Source: "..\plugin\*"; Excludes: "install-windows.ps1"; DestDir: "{app}\plugin"; Components: ide; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\LLMs Drive Analyzer"; Filename: "{app}\llms-drive-analyzer.exe"; Check: ShortcutAvailable('{group}\LLMs Drive Analyzer.lnk')
Name: "{group}\Configure IDE Plugins & MCP"; Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\plugin\install-windows.ps1"""; WorkingDir: "{app}"; Components: ide; Check: ShortcutAvailable('{group}\Configure IDE Plugins & MCP.lnk')
Name: "{group}\Uninstall LLMs Drive Analyzer"; Filename: "{uninstallexe}"; Check: ShortcutAvailable('{group}\Uninstall LLMs Drive Analyzer.lnk')
Name: "{autodesktop}\LLMs Drive Analyzer"; Filename: "{app}\llms-drive-analyzer.exe"; Tasks: desktopicon; Check: ShortcutAvailable('{autodesktop}\LLMs Drive Analyzer.lnk')

[Run]
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File ""{app}\plugin\install-windows.ps1"" -Action AddPath"; Flags: runhidden logoutput; Tasks: addtopath
Filename: "{app}\llms-drive-analyzer.exe"; Description: "Launch LLMs Drive Analyzer"; Flags: nowait postinstall skipifsilent unchecked

[UninstallRun]
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File ""{app}\plugin\install-windows.ps1"" -Action Uninstall"; Flags: runhidden logoutput; RunOnceId: "CleanupUserIntegration"

[Code]
procedure CurStepChanged(CurStep: TSetupStep);
var
  Tasks: TStringList;
  Client, Clients: String;
  I, ExitCode: Integer;
begin
  if CurStep <> ssPostInstall then
    exit;
  Clients := '';
  Tasks := TStringList.Create;
  try
    Tasks.CommaText := WizardSelectedTasks(False);
    for I := 0 to Tasks.Count - 1 do
      if Pos('mcp_', Tasks.Strings[I]) = 1 then
      begin
        Client := Copy(Tasks.Strings[I], 5, Length(Tasks.Strings[I]));
        StringChangeEx(Client, '_', '-', True);
        if Clients <> '' then
          Clients := Clients + ',';
        Clients := Clients + Client;
      end;
  finally
    Tasks.Free;
  end;
  if Clients = '' then
    exit;
  if not Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' +
    ExpandConstant('{app}\plugin\install-windows.ps1') + '" -Targets "' + Clients + '"',
    ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ExitCode) or (ExitCode <> 0) then
  begin
    Log('MCP configuration failed for one or more selected clients: ' + Clients);
    SuppressibleMsgBox('Some selected clients could not be configured. Open Configure IDE Plugins & MCP from the Start menu to see the details.',
      mbError, MB_OK, IDOK);
  end;
end;

function ShortcutAvailable(Link: String): Boolean;
begin
  Result := not FileExists(ExpandConstant(Link));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  PreviousDir, Destination: String;
begin
  Result := '';
  Destination := RemoveBackslashUnlessRoot(WizardDirValue);
  if RegQueryStringValue(HKCU,
    'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#AppGuid}_is1',
    'InstallLocation', PreviousDir) and (PreviousDir <> '') then
  begin
    if CompareText(RemoveBackslashUnlessRoot(PreviousDir), Destination) <> 0 then
      Result := 'Uninstall the existing copy before choosing a different installation folder.';
    exit;
  end;

  if FileExists(AddBackslash(Destination) + 'llms-drive-analyzer.exe') or
     DirExists(AddBackslash(Destination) + 'plugin') or
     FileExists(AddBackslash(Destination) + 'plugin') then
    Result := 'This folder already contains application or plugin files. Choose another folder.';
end;
