; Inno Setup script for Folio. Compile through build/build.ps1 so the
; version and the verified publish folder are supplied together.
;
; Per-user install: no administrator rights, files under
; %LOCALAPPDATA%\Programs\Folio, a Start entry under the app's name and an
; uninstaller in Settings > Apps. Folio is added to the "Open with" list for
; every format it reads and listed in Settings > Apps > Default apps, where it
; can be chosen for any of them; it never takes over a default itself. The library,
; reading positions and settings live in %LOCALAPPDATA%\folio and are left
; alone by install, upgrade and uninstall.

#define AppName "Folio"
#define AppExe "Folio.exe"
#define AppUserModelId "IanRastall.Folio"
#define ProgId "Folio.Book"
; Every extension Folio reads (FORMATS in core/domain/src/formats.rs), for Open with and Default apps.
#dim Extensions[44] {".pdf", ".epub", ".fb2", ".fbz", ".cbz", ".cbr", ".cb7", ".cbt", ".txt", ".html", ".htm", ".xhtml", ".md", ".markdown", ".mobi", ".azw", ".azw3", ".kf8", ".prc", ".djvu", ".djv", ".xps", ".oxps", ".docx", ".docm", ".dotx", ".dotm", ".odt", ".ott", ".fodt", ".rtf", ".chm", ".pdb", ".text", ".xht", ".png", ".jpg", ".jpeg", ".jfif", ".gif", ".webp", ".bmp", ".tif", ".tiff"}
#define CapabilitiesKey "Software\IanRastall\" + AppName + "\Capabilities"
#ifndef AppVersion
  #error AppVersion must be supplied by build.ps1
#endif

[Setup]
AppId={{3E9B6A51-0C47-4C9E-9F2B-6A8D1E54F0C7}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Ian Rastall
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
DisableDirPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 11 24H2, as the app and Jupiter.UI require. EPUB books also need the
; Microsoft Edge WebView2 Runtime, which is part of Windows 11.
MinVersion=10.0.26100
; The app holds this mutex while it runs, so Setup asks for it to be closed first.
AppMutex=Folio.SingleInstance
CloseApplications=no
RestartApplications=no
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppExe}
SetupIconFile=..\src\Folio.App\Assets\AppIcon.ico
WizardStyle=modern
LicenseFile=..\LICENSE
Compression=lzma2/max
SolidCompression=yes
; Tell Explorer and Start to refresh icons and Open with after install and
; uninstall, so a reinstall does not leave a blank Start menu icon.
ChangesAssociations=yes
OutputDir=..\dist
OutputBaseFilename=Folio-{#AppVersion}-win-x64-setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[InstallDelete]
; A Jupiter folder in Start is never used; Start lists the app by name.
Type: files; Name: "{autoprograms}\Jupiter\{#AppName}.lnk"
Type: dirifempty; Name: "{autoprograms}\Jupiter"

[Files]
Source: "..\dist\Folio\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs; Excludes: "*.pdb"
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}\licenses"; DestName: "THIRD_PARTY_NOTICES.txt"; Flags: ignoreversion
Source: "..\third_party\pdfium\LICENSE"; DestDir: "{app}\licenses\pdfium"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\third_party\pdfium\licenses\*"; DestDir: "{app}\licenses\pdfium"; Flags: ignoreversion
; UnRAR (for RAR comics) is used under its licence, which must ship with Folio.
Source: "..\third_party\licenses\unrar-license.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
; Tesseract OCR and the libraries its DLLs come from.
Source: "..\third_party\licenses\tesseract\*"; DestDir: "{app}\licenses\tesseract"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; AppUserModelID: "{#AppUserModelId}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; AppUserModelID: "{#AppUserModelId}"; Tasks: desktopicon

[Registry]
; Open with and Default apps. Folio owns one ProgID and lists it for every
; format it reads; Settings > Apps > Default apps > Folio then offers each
; type, so Folio can be made the default for any or all of them. Install
; never changes a default itself. Uninstall removes entries in reverse order,
; so the parent keys listed first go last, once they are empty.
Root: HKA; Subkey: "Software\IanRastall"; Flags: uninsdeletekeyifempty
Root: HKA; Subkey: "Software\IanRastall\{#AppName}"; Flags: uninsdeletekeyifempty
Root: HKA; Subkey: "Software\Classes\{#ProgId}"; ValueType: string; ValueName: ""; ValueData: "Book"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\{#ProgId}"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "Book"
Root: HKA; Subkey: "Software\Classes\{#ProgId}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#AppExe},0"
Root: HKA; Subkey: "Software\Classes\{#ProgId}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#AppName}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKA; Subkey: "{#CapabilitiesKey}"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#AppName}"; Flags: uninsdeletekey
Root: HKA; Subkey: "{#CapabilitiesKey}"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Reads books, comics and documents."
Root: HKA; Subkey: "{#CapabilitiesKey}"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\{#AppExe},0"
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#AppName}"; ValueData: "{#CapabilitiesKey}"; Flags: uninsdeletevalue
#define Index
#sub RegisterExtension
Root: HKA; Subkey: "Software\Classes\{#Extensions[Index]}\OpenWithProgids"; ValueType: string; ValueName: "{#ProgId}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: "{#Extensions[Index]}"; ValueData: ""
Root: HKA; Subkey: "{#CapabilitiesKey}\FileAssociations"; ValueType: string; ValueName: "{#Extensions[Index]}"; ValueData: "{#ProgId}"
#endsub
#for {Index = 0; Index < DimOf(Extensions); Index++} RegisterExtension

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
