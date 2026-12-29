[Setup]
AppId=com.github.mvriu5.groovify
AppName=Groovify
AppVersion={#Version}
AppPublisher=mvriu5
AppPublisherURL=https://github.com/mvriu5/groovify
DefaultDirName={localappdata}\Programs\Groovify
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\assets\groovify.ico
UninstallDisplayIcon={app}\groovify.exe
OutputDir=..\dist
OutputBaseFilename=Groovify-Windows-X64-Setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "..\dist\groovify.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Groovify"; Filename: "{app}\groovify.exe"

[Run]
Filename: "{app}\groovify.exe"; Description: "Launch Groovify"; Flags: nowait postinstall skipifsilent
