# Desktop packages

Both builders read the version from `crates/msx-desktop/Cargo.toml` and verify
the allowlist, sizes and SHA-256 digests in `seed/manifest.json`. The only starter
battery is generated from the PAC2 header and 8,190 zero bytes. The resource
test pins its digest. Builders never read a live save or a user's library.

The installer owns the application and its bundled resources. Studio copies
missing files into the selected workspace on launch. An existing ROM, save,
disk, game or preference takes priority over bundled defaults. Only a slot-2
battery matching the active FM-PAC ROM hash can be seeded. Upgrades and
uninstall leave that workspace alone.

## Building locally

Use PowerShell 7.4+ and prefetch locked Cargo dependencies for the required
targets before offline builds. Run `./packaging/test-resources.ps1` to verify
both metadata options, notices, app metadata and icon sizes.

- **Windows** · Follow the [Windows guide](windows/README.md) for x64 and
  ARM64 builds, installer tests and workspace selection.
- **macOS** · Install the Xcode command line tools and add both Rust targets.
  Use an existing output directory. The script builds both slices,
  verifies the combined executable, then packages the app into a single PKG.

```powershell
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo fetch --locked --target aarch64-apple-darwin --target x86_64-apple-darwin
./packaging/macos/build-package.ps1 -OutputDirectory $HOME
```

On macOS the app lives in `/Applications/MSX Studio.app` and data defaults
to `~/Library/Application Support/MSX Studio`. By default the executable is
ad hoc signed and the package unsigned. Supply `-AppIdentity` and
`-InstallerIdentity` together for Developer ID signing. Notarization is separate.

## Automation and updates

[Desktop installers](../.github/workflows/packages.yml) runs on GitHub-hosted
Windows x64, Windows ARM64, Apple silicon and Intel Mac runners. Dispatch it
without **release** to test and collect build artifacts. Select **release**
on the default branch or push a matching version tag to publish after all
checks pass. Each release needs a new desktop version. Windows and macOS
share the same firmware allowlist. The universal package is exercised on
both Apple silicon and Intel.

Studio checks for a newer stable GitHub release with the matching installer
and SHA-256 digest. A local build or commit alone cannot trigger an update.
Keep the filenames `MSX-Studio-<version>-windows-x64-Setup.exe`,
`MSX-Studio-<version>-windows-arm64-Setup.exe` and
`MSX-Studio-<version>-macos-universal.pkg`. Installation uses the complete
new setup program, so installer changes travel with the app.

The updater uses the public release API. A digest verifies transfer integrity.
Publisher signing is separate. After release, run the live download test
without credentials. It downloads each package without executing it.

```powershell
cargo test --locked -p msx-desktop --lib verify_published_installers -- --ignored --nocapture
```
