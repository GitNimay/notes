# Notes: Windows release research (Inno Setup, GitHub Actions, in-app update)

Scope: `notes` (Rust, GPUI 0.2.2, DirectX, no console, ~7 MB exe), public repo `GitNimay/notes`.
Method: primary docs and runner readmes, plus measurements in a scratch crate (not in the repo). Bracketed numbers `[n]` refer to the Sources list at the end.

## TL;DR

- **Inno Setup 6.7.1 is preinstalled** on the runner images (Windows 2025 and 2022 readmes). No install step needed. [1][2]
- **GPUI needs `fxc.exe` for release builds.** Its build script finds it via `where.exe` or a hard-coded SDK 10.0.26100.0 path. The runner image ships that SDK. Debug builds skip shader compilation. [13]
- **Change `PrivilegesRequiredOverridesAllowed=dialog` to `commandline`.** With `dialog`, a first install can go admin (HKLM, Program Files). A later per-user silent update then installs a second copy. Folder choice is still fully user-controlled with `commandline`. [4]
- **ureq 3 defaults to rustls, which adds about 2.8 MB.** Use `native-tls` and set the provider explicitly. Enabling the feature alone panics at runtime (tested). Measured cost: about +0.74 MB. [21]
- **Silent update:** the app must exit before the installer runs. Relaunch with a `[Run]` entry marked `nowait skipifnotsilent`.
- **Artifact Signing (formerly Trusted Signing) price could not be verified** from Microsoft's pages. SignPath (free for OSI-licensed OSS) is the free option to check first. [14][16][17]

---

## 1. Inno Setup

### 1.1 Is it preinstalled?

| Image | Inno Setup | Source |
|---|---|---|
| Windows 2025 (`windows-latest` today) | 6.7.1 (Tools section) | [1] |
| Windows 2022 | 6.7.1 | [2] |

- `windows-latest` currently maps to the 2025 image. Confirm in the first workflow log.
- Latest upstream is 6.7.3 (`winget show JRSoftware.InnoSetup`). Use the preinstalled 6.7.1 in CI, or add `choco install innosetup --version=6.7.3 -y` if you need the newer version.
- Default ISCC path on the runner: `C:\Program Files (x86)\Inno Setup 6\ISCC.exe`. Check it with `Test-Path` on the first run.
- Local dev install: `winget install -e --id JRSoftware.InnoSetup` (verified id). Community alternative: `choco install innosetup -y`.

### 1.2 `installer/notes.iss`

Paths are relative to the `.iss` file. Create `GUID` once with `[guid]::NewGuid()` and never change it. The doubled `{{` is required because the AppId starts with `{`.

```iss
; installer/notes.iss
#ifndef MyAppVersion
  #define MyAppVersion "0.0.0"
#endif
#define MyAppName "Notes"
#define MyAppExe  "notes.exe"

[Setup]
; Generate once, keep forever. Format: {{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}
AppId={{REPLACE-WITH-GENERATED-GUID}}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
VersionInfoVersion={#MyAppVersion}.0
AppPublisher=GitNimay
DefaultDirName={autopf}\Notes            ; lowest -> %LOCALAPPDATA%\Programs\Notes [4][8]
DefaultGroupName=Notes
DisableProgramGroupPage=yes
DisableDirPage=no                        ; user picks the folder
UsePreviousAppDir=yes                    ; default, stated explicitly [5]
PrivilegesRequired=lowest                ; no UAC, ever, for this installer
PrivilegesRequiredOverridesAllowed=commandline   ; NOT dialog (see 1.4)
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Notes-Setup-{#MyAppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#MyAppExe}
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
AppMutex=NotesSingleInstance             ; app must create this named mutex [7]
CloseApplications=yes                    ; Restart Manager, default yes [6]
RestartApplications=no                   ; our [Run] relaunches; avoids double start

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "startup";     Description: "Launch Notes when Windows starts"; Flags: unchecked

[Files]
Source: "..\target\release\{#MyAppExe}"; DestDir: "{app}"; Flags: ignoreversion restartreplace

[Icons]
Name: "{group}\Notes";          Filename: "{app}\{#MyAppExe}"
Name: "{autodesktop}\Notes";    Filename: "{app}\{#MyAppExe}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Notes"; ValueData: """{app}\{#MyAppExe}"""; Flags: uninsdeletevalue; Tasks: startup

[Run]
; Interactive: optional "Launch" checkbox on the finish page [9]
Filename: "{app}\{#MyAppExe}"; Description: "Launch Notes"; Flags: nowait postinstall skipifsilent
; Silent (in-app update or /VERYSILENT deploy): relaunch automatically
Filename: "{app}\{#MyAppExe}"; Flags: nowait runasoriginaluser skipifnotsilent

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Dir: String;
begin
  // Keep user notes by default. Ask only in interactive uninstalls; default is No.
  if (CurUninstallStep = usPostUninstall) and not UninstallSilent then
  begin
    Dir := ExpandConstant('{userappdata}\Notes');
    if DirExists(Dir) and
       (MsgBox('Also delete your notes in ' + Dir + '?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES) then
      DelTree(Dir, True, True, True);
  end;
end;
```

Build (CI or local):

```powershell
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" "/DMyAppVersion=0.2.0" installer\notes.iss
# -> dist\Notes-Setup-0.2.0.exe
```

`VersionInfoVersion` needs four numeric parts, so `0.2.0` becomes `0.2.0.0`.

### 1.3 Uninstall policy

- **Recommendation: keep `%APPDATA%\Notes` by default.** Notes is user data. Losing it on an uninstall is the worst outcome.
- The snippet asks once in interactive uninstalls, with the default answer **No**. Silent uninstalls keep data.
- Do not use `[UninstallDelete]` for user data. It is for files the app creates inside `{app}`.

### 1.4 Install-mode pitfall (why `commandline`, not `dialog`)

- `PrivilegesRequired=lowest` means setup never elevates, and `{autopf}` resolves to the per-user Programs folder. [4][8]
- With `dialog`, the user can pick "all users" on the first install. That install uses HKLM and Program Files. Our per-user silent update does not elevate, so it sees no previous install in HKCU. It then installs a second copy under `%LOCALAPPDATA%\Programs`. The admin copy needs UAC to update. (Expected from Inno's per-mode registry lookup. Confirm in a VM before relying on it.)
- With `commandline`, the only way to get an admin install is an explicit `/ALLUSERS` flag, which the updater never passes. Folder choice still works in the wizard.

---

## 2. Silent in-place update

### 2.1 Command (run by the app after it has downloaded and verified the installer)

```text
"%TEMP%\Notes-Setup-0.2.0.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /CLOSEAPPLICATIONS /DIR="C:\Users\me\AppData\Local\Programs\Notes" /LOG="C:\Users\me\AppData\Local\Temp\notes-update.log"
```

Pass full paths from Rust. Do not rely on `%TEMP%` expansion.

| Flag | Why | Source |
|---|---|---|
| `/VERYSILENT` | No wizard and no progress window. `/SILENT` shows progress; use it only for debugging. | [3] |
| `/SUPPRESSMSGBOXES` | Message boxes take their default answers. Works only with `/SILENT` or `/VERYSILENT`. | [3] |
| `/NORESTART` | No reboot prompt. | [3] |
| `/SP-` | Skips the "This will install..." startup prompt, which is not hidden by silent mode. | [3] |
| `/CLOSEAPPLICATIONS` | Restart Manager closes apps holding our files (default `yes`; explicit is clearer). | [3][6] |
| `/DIR=...` | Explicit previous folder. Belt and braces with `UsePreviousAppDir`. | [3][5] |
| `/LOG=...` | Diagnose failures. | [3] |
| `/NOCANCEL` | Not needed: silent mode has no cancel button. | [3] |
| `/RESTARTAPPLICATIONS` | Do not pass it. Our `[Run]` entry relaunches. | [3] |

**Does it reuse the install dir and privilege mode?**
- Dir: yes. `UsePreviousAppDir` (default `yes`) pre-fills the folder from the registry, and `/DIR` makes it explicit. [5]
- Privilege mode: with `lowest` plus `commandline`, the install is always per-user and never elevates. [4]

### 2.2 Relaunch after a silent install

- `[Run]` with `nowait` (do not wait for the app) and `skipifnotsilent` (only when silent) is in the snippet above. [9]
- Interactive installs keep the "Launch Notes" checkbox from `postinstall skipifsilent`.
- A silent first install (`/VERYSILENT` from a deploy script) also relaunches. Acceptable.

### 2.3 Flow in the app

1. Check GitHub (section 3). If newer: download installer to `%TEMP%`.
2. Download `SHA256SUMS.txt`. Compare the installer's SHA-256 against its line. Abort on mismatch.
3. Spawn the installer detached (do not wait on it).
4. **Exit the app immediately.** The installer checks `AppMutex` and closes apps via Restart Manager, but a running app blocks the mutex check and locks the exe.
5. The installer replaces files, then `[Run]` starts the new `notes.exe`.

### 2.4 Pitfalls

| Pitfall | Mitigation |
|---|---|
| Running exe is locked | App exits first. `restartreplace` on the `[Files]` entry defers any stubborn replacement to reboot. [6] |
| `AppMutex` check races with app exit | Exit right after spawning. Installer startup takes longer than process teardown. `CloseApplications` is the backup. Test it. |
| Previous install in Program Files needs UAC | Avoided by `commandline` (section 1.4). |
| Old app still running (crash, hang) | `CloseApplications=yes` closes it via Restart Manager. `force` kills it and risks unsaved notes; do not use it. |
| "Launch at startup" enabled | Updates leave the HKCU Run value alone; uninstall removes it (`uninsdeletevalue`). |

---

## 3. GitHub Releases API (in-app check)

### 3.1 Request

```text
GET https://api.github.com/repos/GitNimay/notes/releases/latest
User-Agent: Notes-Updater/0.2.0          # REQUIRED; no UA gives 403 [12]
Accept: application/vnd.github+json      [10]
X-GitHub-Api-Version: 2022-11-28         [10][12]
```

Quick test:

```powershell
curl.exe -sSL -H "User-Agent: Notes-Updater/0.2.0" -H "Accept: application/vnd.github+json" https://api.github.com/repos/GitNimay/notes/releases/latest
```

### 3.2 Fields you need

| Field | Type | Use |
|---|---|---|
| `tag_name` | string | Version (`v0.2.0` -> `0.2.0`) |
| `body` | string or null | Changelog text to show |
| `draft`, `prerelease` | bool | Always false here (the endpoint excludes both) |
| `assets[].name` | string | Find `Notes-Setup-*.exe` and `SHA256SUMS.txt` |
| `assets[].browser_download_url` | string | Download URL (no API quota used) |
| `assets[].size` | int | Progress bar and sanity check |
| `assets[].digest` | `sha256:...` or null | Optional second hash source; present for newer uploads |

Source: [10]

### 3.3 Limits and edge cases

- `/releases/latest` returns only a published release that is neither draft nor prerelease. [10]
- No qualifying release returns **404**. Treat it as "no update", not an error.
- Unauthenticated limit: **60 requests/hour per IP**. Checking at startup plus every 6 hours is about 4 per day per user, well inside the limit. [11]
- Prerelease tags such as `v0.3.0-beta.1` are invisible to `/latest`. That is the intended opt-out.

### 3.4 Checksum format (recommended)

One `SHA256SUMS.txt` asset in `sha256sum` format. Lowercase hex, two spaces, file name. This covers every release asset in one small download.

```text
3f1c...e9a0  Notes-Setup-0.2.0.exe
b07d...21c4  Notes-0.2.0-portable.zip
```

- The updater downloads `SHA256SUMS.txt` (about 200 bytes), finds the line for the installer name, and compares it to the SHA-256 of the downloaded installer.
- The API `digest` field is an optional second source. Do not rely on it alone.
- Limit: a checksum on the same release does not defend against a compromised GitHub account or release. Only code signing does (section 6).

---

## 4. GitHub Actions

### 4.1 fxc.exe and pins

- **fxc:** the runner readme lists Windows SDK **10.0.26100.0** [1] (it does not name `fxc.exe`). GPUI 0.2.2 checks `GPUI_FXC_PATH`, then `where.exe fxc.exe`, then `...\Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe`, and panics if none exist. [13] The shader step runs only when `debug_assertions` is off, so `cargo test` and debug builds need no fxc. The steps below set `GPUI_FXC_PATH` explicitly, so the SDK version does not matter.

Pins (resolved from GitHub today):

| Action | Pin | Notes |
|---|---|---|
| `actions/checkout` | `3d3c42e5aac5ba805825da76410c181273ba90b1` # v7.0.1 | commit SHA |
| `Swatinem/rust-cache` | `d1527c8f67ef9af357290475d4af4b0fab8f12e0` # v2.9.3 | commit SHA of the tag [23] |
| `softprops/action-gh-release` | `88b783939ccdbabad21b9a37510aed7fad5f2e60` # v3.0.5 | commit SHA of the tag [22] |
| `dtolnay/rust-toolchain` | `@stable` (branch by design; no tags) | Pin a SHA when you copy it in |

Pin by SHA and keep the version in a comment. Re-resolve with `gh api repos/<o>/<r>/git/ref/tags/<tag>` when you update.

### 4.2 `.github/workflows/ci.yml`

```yaml
name: ci
on:
  push:
    branches: [main]
  pull_request:
permissions:
  contents: read
concurrency:
  group: ci-${{ github.ref }}
  cancel-in-progress: true
jobs:
  check:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: rustfmt, clippy
      - uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3
      - name: Locate fxc.exe for gpui
        shell: pwsh
        run: |
          $fxc = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter fxc.exe -ErrorAction SilentlyContinue |
                 Where-Object FullName -match '\\x64\\fxc\.exe$' | Sort-Object FullName | Select-Object -Last 1
          if (-not $fxc) { throw 'fxc.exe not found' }
          "GPUI_FXC_PATH=$($fxc.FullName)" | Out-File -Append -Encoding utf8 $env:GITHUB_ENV
      - run: cargo fmt --all -- --check
      - run: cargo clippy --all-targets --locked -- -D warnings
      - run: cargo test --locked
      - run: cargo build --release --locked
```

### 4.3 `.github/workflows/release.yml`

```yaml
name: release
on:
  push:
    tags: ['v*']
permissions:
  contents: write                     # required by softprops [22]
concurrency:
  group: release-${{ github.ref }}
  cancel-in-progress: false
jobs:
  release:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3

      - name: Tag must equal Cargo.toml version
        shell: pwsh
        run: |
          $tag = '${{ github.ref_name }}'.TrimStart('v')
          $ver = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
          if ($tag -ne $ver) { throw "tag $tag != Cargo.toml $ver" }
          "VERSION=$ver" | Out-File -Append -Encoding utf8 $env:GITHUB_ENV

      - name: Locate fxc.exe for gpui
        shell: pwsh
        run: |
          $fxc = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter fxc.exe -ErrorAction SilentlyContinue |
                 Where-Object FullName -match '\\x64\\fxc\.exe$' | Sort-Object FullName | Select-Object -Last 1
          if (-not $fxc) { throw 'fxc.exe not found' }
          "GPUI_FXC_PATH=$($fxc.FullName)" | Out-File -Append -Encoding utf8 $env:GITHUB_ENV

      - run: cargo build --release --locked

      - name: Build installer and portable zip
        shell: pwsh
        run: |
          New-Item -ItemType Directory -Force dist | Out-Null
          & "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" "/DMyAppVersion=$env:VERSION" installer\notes.iss
          if ($LASTEXITCODE -ne 0) { throw 'ISCC failed' }
          Compress-Archive -Path target\release\notes.exe -DestinationPath "dist\Notes-$env:VERSION-portable.zip" -Force

      - name: SHA-256 checksums
        shell: pwsh
        run: |
          $lines = Get-ChildItem dist -File -Filter 'Notes-*' | ForEach-Object {
            '{0}  {1}' -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name
          }
          $lines | Set-Content -Encoding ascii dist\SHA256SUMS.txt
          Get-Content dist\SHA256SUMS.txt

      - uses: softprops/action-gh-release@88b783939ccdbabad21b9a37510aed7fad5f2e60 # v3.0.5
        with:
          files: |
            dist/Notes-Setup-*.exe
            dist/Notes-*-portable.zip
            dist/SHA256SUMS.txt
          generate_release_notes: true
          fail_on_unmatched_files: true
          prerelease: ${{ contains(env.VERSION, '-') }}   # v0.3.0-beta.1 -> hidden from /latest [22]
```

Notes:
- `tag_name` defaults to `github.ref_name`. `name` defaults to the tag. [22]
- Pre-release tags (containing `-`) are marked prerelease, so `/releases/latest` ignores them.
- Releases created with the default token do not trigger other workflows on the `release` event. Not needed here.

---

## 5. HTTP and hashing crates

### 5.1 Measured (scratch crate, Windows release profile with LTO and codegen-units=1, `GET api.github.com`)

| Variant | Binary size | Delta vs bare | Runtime check |
|---|---|---|---|
| Bare `main` | 0.119 MB | - | - |
| `curl.exe` via `std::process::Command` | 0.216 MB | +0.10 MB | OK (2271-byte response) |
| `ureq` 3, `native-tls`, explicit provider | 0.855 MB | +0.74 MB | OK (2271-byte response) |
| `ureq` 3, default (rustls + aws-lc-rs) | 2.894 MB | +2.77 MB | not run |
| `sha2` 0.10 | 0.135 MB | +0.02 MB | OK |

- ureq 3.6.0, default features = rustls + gzip. [21]
- Gotcha confirmed by test: `features = ["native-tls"]` alone **panics** at runtime ("provider is Rustls but feature is not enabled"). You must set the provider in the agent config (snippet below).
- The app itself was not built with these deps, so expect the deltas to be close but not exact.

### 5.2 Recommendation

- **HTTP: `ureq` 3 with `native-tls`.** About +0.74 MB (roughly 10% of 7 MB). It uses the Windows certificate store (Schannel), so corporate proxy and AV root certificates work. Redirects to the download host are followed. Errors are typed.
- **Fallback if size matters more than anything:** `curl.exe` (+0.10 MB). It ships in `C:\Windows\System32` on Windows 10 1803+ and 11. Costs: spawning a console tool from a GUI exe flashes a console unless you set `CREATE_NO_WINDOW` (`0x0800_0000`); error handling is exit codes plus stderr.
- **Hash: `sha2` 0.10** (+0.02 MB, pure Rust).
- **Version compare: hand-rolled, not `semver`.** Strip the leading `v`, split on `.`, parse three `u64`, compare tuples. Skipped: the `semver` crate; add it when you need prerelease ordering.

```toml
# Cargo.toml (runtime deps only)
ureq = { version = "3", default-features = false, features = ["native-tls"] }
sha2 = "0.10"
```

```rust
// Required: without this, ureq 3 picks rustls and panics at runtime.
use ureq::tls::{TlsConfig, TlsProvider};
let agent: ureq::Agent = ureq::Agent::config_builder()
    .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build())
    .build()
    .into();
```

Add the same `User-Agent` and `Accept` headers from section 3.1 on every request.

---

## 6. Unsigned exe: SmartScreen and signing

### 6.1 What friends see

1. "Windows protected your PC" (SmartScreen).
2. Click **More info**, then **Run anyway**.

The prompt goes away once the file has enough download reputation. [19] Installer downloads through the browser trigger it; the in-app updater (no browser) generally does not. Verify on a clean VM.

### 6.2 Signing options (later)

| Option | Cost | Eligibility | SmartScreen | Notes |
|---|---|---|---|---|
| Azure Artifact Signing (renamed from Trusted Signing) | Basic price not visible on the page I could read. 5,000 signatures/month included. | Needs a paid Azure subscription (no free/trial/sponsored). Individual developer validation exists. Check the country list in the quickstart prerequisites. | Reputation builds over time. [14][15][16] | Managed HSM, works with signtool. Does not issue EV certs. |
| SignPath Foundation | Free | OSI-licensed public OSS. Published code-signing policy on the home page. MFA for all maintainers. Approval per release. Project must already ship. [17] | Reputation builds over time. | Add a `LICENSE` file first. Confirm exe/installer support with SignPath. |
| Certum Open Source certificate | From EUR 69 (electronic "code" listing; the vendor's price, not 2026-confirmed). | OSS project. | Certum says it is trusted and builds reputation over time. [18] | Max validity 459 days since Feb 2026, so renew yearly. |

Recommendation: apply to **SignPath** first (free). Use Artifact Signing if you can pay. Signing is "later"; nothing in this doc depends on it.

---

## 7. Alternatives (sanity check)

- **Velopack**: per-user install to `%LocalAppData%\{packId}` by default. Setup.exe takes `--installto <dir>` on the command line, but the end user gets no folder picker. Good updater, wrong fit for "user chooses the folder." [20]
- **cargo-packager / cargo-dist**: packaging and release helpers. Not evaluated in depth; they still need an installer format and an updater you would write yourself.
- **MSIX / winget**: MSIX installs into the protected WindowsApps store path and needs a trusted signature to install. Winget is a distribution channel (manifest PRs to winget-pkgs), not an updater. Neither lets the user pick a folder.
- **Why Inno + custom updater fits:** Inno gives the folder picker, shortcuts, startup task and clean uninstall. The updater is a small Rust module (check, download, SHA-256, spawn, exit).

---

## 8. Release ergonomics

### 8.1 Recommendation: `scripts/release.ps1` (not release-please)

- release-please [24] adds a bot and a second version PR per release. For one developer, a short script is simpler and runs locally.

```powershell
# scripts/release.ps1 -Version 0.2.0
param([Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version)
$ErrorActionPreference = 'Stop'
$tag = "v$Version"
if (git status --porcelain) { throw 'working tree not clean' }
if ((git rev-parse --abbrev-ref HEAD) -ne 'main') { throw 'not on main' }
if (git rev-parse -q --verify "refs/tags/$tag") { throw "$tag already exists" }

$path = Join-Path (Get-Location) 'Cargo.toml'
$text = [IO.File]::ReadAllText($path)
$new  = [regex]::new('(?m)^version = ".*?"').Replace($text, "version = `"$Version`"", 1)
[IO.File]::WriteAllText($path, $new)            # no BOM, unlike Set-Content -Encoding utf8 on 5.1

cargo metadata --format-version 1 --no-deps | Out-Null   # refreshes the root version in Cargo.lock
git add Cargo.toml Cargo.lock
git commit -m "release: $tag"; if ($LASTEXITCODE) { throw 'commit failed' }
git tag -a $tag -m "Notes $tag"
git push origin HEAD $tag; if ($LASTEXITCODE) { throw 'push failed' }
```

Usage: `pwsh scripts/release.ps1 -Version 0.2.0`. The tag push starts `release.yml`, which re-checks the version.

---

## 9. Unverified (test before relying on)

- Artifact Signing price and country eligibility (pages did not render).
- Second-copy behavior in 1.4, and the `AppMutex` timing race in 2.3. Test a real `/VERYSILENT` upgrade on a clean VM with an admin install and a per-user install.
- Assumes the default branch is `main`.

## Sources

1. https://github.com/actions/runner-images/blob/main/images/windows/Windows2025-Readme.md (Inno Setup 6.7.1, SDK 10.0.26100.0)
2. https://github.com/actions/runner-images/blob/main/images/windows/Windows2022-Readme.md (Inno Setup 6.7.1)
3. https://jrsoftware.org/ishelp/topic_setupcmdline.htm
4. https://jrsoftware.org/ishelp/topic_setup_privilegesrequired.htm
5. https://jrsoftware.org/ishelp/topic_setup_usepreviousappdir.htm
6. https://jrsoftware.org/ishelp/topic_setup_closeapplications.htm
7. https://jrsoftware.org/ishelp/topic_setup_appmutex.htm
8. https://jrsoftware.org/ishelp/topic_consts.htm
9. https://jrsoftware.org/ishelp/topic_runsection.htm
10. https://docs.github.com/en/rest/releases/releases
11. https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api
12. https://docs.github.com/en/rest/using-the-rest-api/getting-started-with-the-rest-api
13. https://docs.rs/crate/gpui/0.2.2/source/build.rs (read from local cargo registry copy)
14. https://learn.microsoft.com/en-us/azure/artifact-signing/faq
15. https://learn.microsoft.com/en-us/azure/artifact-signing/overview
16. https://azure.microsoft.com/en-us/pricing/details/artifact-signing/ (price not rendered)
17. https://signpath.org/terms.html
18. https://shop.certum.eu/open-source-code-signing-code.html (via search listing)
19. https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation
20. https://docs.velopack.io/packaging/installer and https://docs.velopack.io/packaging/operating-systems/windows
21. https://github.com/algesten/ureq and https://crates.io/crates/ureq (3.6.0 in local registry)
22. https://github.com/softprops/action-gh-release
23. https://github.com/Swatinem/rust-cache
24. https://github.com/googleapis/release-please-action
25. winget: `JRSoftware.InnoSetup` (6.7.3 latest), queried locally
