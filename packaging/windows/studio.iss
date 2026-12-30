[Setup]
AppId={{37AC8252-939B-4291-9468-A877546D8847}
AppName=NanoVNA-F Studio
AppVersion={#StudioVersion}
DefaultDirName={localappdata}\Programs\NanoVNA-F Studio
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputFolder}
OutputBaseFilename=NanoVNA-F-Studio-{#StudioVersion}-Windows-x64
Compression=lzma2
SolidCompression=yes
SetupIconFile=..\..\assets\studio.ico
WizardStyle=modern
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\NanoVNA-F-Studio.exe
[Files]
Source: "{#StudioBinary}"; DestDir: "{app}"; DestName: "NanoVNA-F-Studio.exe"; Flags: ignoreversion
[Icons]
Name: "{userprograms}\NanoVNA-F Studio"; Filename: "{app}\NanoVNA-F-Studio.exe"
Name: "{userprograms}\NanoVNA-F Studio (Software graphics)"; Filename: "{app}\NanoVNA-F-Studio.exe"; Parameters: "--software"
Name: "{userprograms}\NanoVNA-F Studio (OpenGL)"; Filename: "{app}\NanoVNA-F-Studio.exe"; Parameters: "--opengl"
