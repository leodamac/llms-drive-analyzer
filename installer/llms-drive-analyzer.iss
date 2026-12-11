#ifndef AppVersion
  #define AppVersion "0.2.0"
#endif

[Setup]
AppId={{8D6E4A1B-7F2C-4C3B-9F5A-3E1A2B4C5D6E}
AppName=LLMs Drive Analyzer
AppVersion={#AppVersion}
AppPublisher=leodamac
AppPublisherURL=https://github.com/leodamac/llms-drive-analyzer
AppSupportURL=https://github.com/leodamac/llms-drive-analyzer/issues
DefaultDirName={localappdata}\Programs\LLMs Drive Analyzer
DefaultGroupName=LLMs Drive Analyzer
PrivilegesRequired=lowest
OutputDir=..\target\release
OutputBaseFilename=llms-drive-analyzer-setup
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\llms-drive-analyzer.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Shortcuts:"
Name: "addtopath"; Description: "Add install directory to User &PATH"; GroupDescription: "System Integration:"
Name: "configureides"; Description: "Run interactive Multi-IDE Plugin / MCP configurator after install"; GroupDescription: "AI Harnesses & IDEs:"; Flags: checkedonce

[Files]
Source: "..\target\release\llms-drive-analyzer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\plugin\*"; DestDir: "{app}\plugin"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\LLMs Drive Analyzer"; Filename: "{app}\llms-drive-analyzer.exe"
Name: "{group}\Configure IDE Plugins & MCP"; Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\plugin\install-windows.ps1"""; WorkingDir: "{app}"
Name: "{group}\Uninstall LLMs Drive Analyzer"; Filename: "{uninstallexe}"
Name: "{autodesktop}\LLMs Drive Analyzer"; Filename: "{app}\llms-drive-analyzer.exe"; Tasks: desktopicon

[Run]
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command ""$p = [Environment]::GetEnvironmentVariable('Path','User'); if ($p -notlike '*{app}*') {{ [Environment]::SetEnvironmentVariable('Path', ($p.TrimEnd(';') + ';{app}'), 'User') }}"""; Flags: runhidden; Tasks: addtopath
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\plugin\install-windows.ps1"""; WorkingDir: "{app}"; Flags: postinstall nowait; Tasks: configureides
Filename: "{app}\llms-drive-analyzer.exe"; Description: "Launch LLMs Drive Analyzer"; Flags: nowait postinstall skipifsilent unchecked
