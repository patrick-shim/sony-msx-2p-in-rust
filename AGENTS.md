# Sony HB-F1XV Rust emulator

The user-authorized implementation lives in this workspace. The C++ reference at
`D:/Desktop/sony-msx-hbf1xv-codex` is strictly READ ONLY: never edit, build, test,
run its executables, or direct outputs or writable media into that directory.

## Architecture

- `cpu`: Z80 instruction semantics and bare CPU T-states; depends only on `Bus`.
- `bus`: transfer contracts, with no knowledge of machine composition or host I/O.
- `devices`: owned hardware state and device protocols; no file access or logging globals.
- `machine`: ROM validation, Sony slot topology, clocks, and component composition.
- `diagnostics`: explicit, bounded tracing and portable dumps; disabled by default.
- `state`: versioned, bounded component codecs and exact continuation; no host I/O.
- `validation`: standalone CPU exerciser host; never intercept BIOS machine execution.
- Binary: host arguments, filesystem I/O, run budgets and presentation of results.

Use encapsulated structs, traits for actual boundaries, and composition. Avoid
self-referential components, shared mutable globals, unsafe code, speculative
frameworks, and empty implementations represented as working hardware.

## Verification

Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and
`cargo test`. Real-asset milestone tests require imported local files; missing
assets must fail explicit asset tests rather than silently pass. Slow CPU
exercisers run separately in release mode and must report all verdicts.
Changes to a released state layout require a version change and an explicit
migration or rejection policy. Never reuse a released version for a new layout.
Keep component codecs exhaustive and test continuation across pending work.

Keep unsupported hardware and accuracy limits explicit. Preserve wrapping,
interrupt ordering, side effects, and determinism. Every corrected regression
needs a focused test. BIOS and test binaries remain local ignored assets.
Guest-software compatibility repairs must be explicit, fingerprinted new copies
with provenance. Never silently patch a loaded game, alter its original image,
or change hardware behavior to conceal a guest programming error.

## Repository hygiene

Keep only maintained source, tests, documentation, setup tools, branding and
required compile/run assets. Use `tests/support/temp_workspace.rs` for owned
test output and join worker threads before its guard drops. Tests must clean
their own files, including panic paths; they must never clean another test's
or the user's data. Real CLI output tests retain the production path boundary
and use a guarded, automatically removed child of `artifacts/`.

Do not leave temporary scripts, galleries, logs, traces, captures, old binaries
or copied test disks in the repository. `target/` is disposable; `dist/` holds
only the current native executable and its current Windows installer. Installer
staging, compiler downloads and validation output belong in an owned OS-temp
directory and are removed after packaging. Preserve firmware, CPU exercisers,
integrity manifests, user settings, battery saves and writable user disks.
Diagnostics remain bounded, disabled by default and explicitly requested.

Documentation must stay bounded and describe the current product. Revise or
replace existing sections when behavior changes; remove obsolete run narratives
and duplicate explanations. Keep validation evidence in executable tests with a
concise current verdict in the guides. Do not append per-run journals or let
Markdown files grow indefinitely. Preserve attribution and accuracy limits.
