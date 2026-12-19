# Windows releases

MSX Studio uses the official **Inno Setup 7.1.1 x64** compiler and its system
light/dark Windows 11 wizard style. The MSVC x64 and ARM64 applications have a native
multi-size icon/version resource and a static C runtime. Setup requires no
administrator rights, services, file associations, startup tasks or VC redist.

Program files default to `%LOCALAPPDATA%\Programs\MSX Studio`. Setup chooses a
separate data folder in this order: explicit `/DATADIR`, the previous setup
choice, a valid portable workspace beside setup or its parent (`dist/` layout),
then `%LOCALAPPDATA%\MSX Studio`. Setup creates this directory if needed.
Shortcuts pass `--workspace`. An installer-owned, versioned UTF-8
`workspace-location.txt` also makes direct EXE/taskbar launches use the same
folder. Explicit `--workspace` overrides that locator. A damaged locator or
unavailable recorded folder produces a recovery error, rather than silently
selecting a blank workspace. Uninstall removes the locator, program files and
shortcuts, and preserves the separate data folder and unknown program files.

The public installer uses the verified HB-F1XV firmware, FM-PAC and blank
slot-2 starter SRAM in `packaging/seed`. Setup prepares the selected workspace
even during a silent update. Existing ROMs, batteries, disks and preferences
take priority. Setup also preserves existing firmware and starter SRAM in the
program folder. The XML ships with GPL text and source provenance, the
compiled MAME index with its CC0 text and provenance.

An automatic update passes `/UPDATEPID`. Setup waits up to 15 seconds for
that process to exit before replacement. A timeout stops the update.

## Build and verification

On a fresh Windows runner with matching native Rust and MSVC, run
`./packaging/windows/build-hosted.ps1 -Architecture x64 -OutputDirectory "$env:RUNNER_TEMP/installers"`
or select `arm64` on Windows 11 ARM. The script fetches locked dependencies,
checks the compiler download and publisher, runs PE and Pascal tests, then
exports only the verified installer. The staging directory is disposable.

Install Rust 1.90+, MSVC and the Windows SDK. Obtain the official
[Inno compiler and verify it](https://jrsoftware.org/inno-setup/downloads/verify)
(Authenticode publisher Pyrsys B.V.). The pinned x64 installer SHA256 is
`8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0`.
Its `/PORTABLE=1 /CURRENTUSER` extraction avoids system associations. Keep the
compiler, staging, Cargo output and logs in an owned temporary directory.

```powershell
$build = Join-Path $env:TEMP 'msx-release-your-unique-id'
New-Item -ItemType Directory -Path $build
Set-Content -LiteralPath (Join-Path $build 'OWNER.txt') -Value 'Owned MSX release workspace'
$iscc = "$build/toolchain/inno/ISCC.exe"
./packaging/windows/verify-release.ps1 -BuildRoot $build -InnoCompiler $iscc
# With VS ARM64 build tools and rustup target add aarch64-pc-windows-msvc
./packaging/windows/build-package.ps1 -Architecture arm64 -BuildRoot $build -InnoCompiler $iscc
```

The x64 gate runs formatting, strict workspace Clippy, workspace tests, Rust 1.90
compatibility, PE/parser and actual Pascal preflight checks, then builds the
static-runtime release and setup. Both builds use locked offline dependencies.
The ARM64 installer uses a 32-bit setup bootstrap for Windows 10/11 on ARM,
then installs the native ARM64 application. The
explicit target keeps `+crt-static` away from host proc macros. PE checks reject
VC/UCRT imports and require icon/version resources. A source fingerprint and
binary SHA256 prevent `-SkipBuild` from reusing a stale or altered executable.
The gate rejects source changes during verification and records counts and
output hashes in `RELEASE-RESULT.json`. This is a repeatable verification
procedure; byte-identical output across different compilers, SDKs, debug paths
or signing timestamps is not claimed.

`build-package.ps1` performs packaging without the full gate. Its
`-WithoutSoftwareDatabase` omits optional XML. Neither script publishes to the
checkout. Review the current outputs and copy only the app/setup to `dist/` as
a separate operator action. `-RequireSigned` is an optional trusted
Authenticode release gate; it supplies no certificate or fabricated signature.
Without an authorized signing integration/certificate, builds are explicitly
unsigned and that optional gate fails.

For wizard-only development **always use `-PreviewOnly`**. Those setups reject
installation even if another input source advances the wizard. Never expose an
installable synthetic payload as a preview.

## Automated acceptance

`test-pe.ps1` checks malformed PE ranges/imports. `test-invoke-logged-native.ps1`
checks quoted arguments, captured streams, exit codes and waiting for the owned
child without waiting for unrelated descendant lifetimes. Both clean their
temporary fixtures. `test-setup.ps1 -BuildRoot $build -InnoCompiler $iscc` compiles/runs the
real Pascal path/default helpers, returning from `InitializeSetup` before a
wizard or install write. Startup Rust tests use guarded OS-temp workspaces and
cover explicit/remembered/portable selection and preservation/protected paths.

`test-lifecycle.ps1` compiles a pair of isolated release fixtures by default.
It installs nothing unless **`-RunInstallLifecycle`** is explicit and coordinated
with the operator. Each run has a unique AppId/shortcut name, no app-closing or
payload-launch action, a silent-only token guard and defaults confined to the
owned fixture root. It verifies legacy no-locator installation, cross-version
upgrade, remembered Unicode directories/shortcut arguments, candidate hashes,
user-data preservation and uninstall cleanup. It preserves an unknown app file.
Synthetic versions are reported as fixtures, not actual release validation.

For the actual previous-to-new release check, supply both `-BaselinePayload`
and `-CandidatePayload` from verified real release/installed payload directories.
Their manifests, hashes and PE versions are checked before installation. The
baseline uses the legacy no-locator setup behavior; the candidate uses the
current template. This tests real app bytes through an isolated installer
identity; it never launches them and does not replace the user's installation.
`verify-release.ps1 -BaselinePayload <previous-payload> -RunInstallLifecycle`
uses its newly built candidate for that gate. Real-user publication, native
launch and upgrade remain separate operator checks. No automation should
uninstall, close or overwrite an unrelated installed instance.
