# MAME mapper catalog importer

Maintainer-only, offline, dependency-free Rust importer for the two pinned CC0
MSX cartridge software lists. It reads metadata, never ROM contents. See the
[catalog policy and provenance](../../src/devices/cartridge/data/README.md).

```text
cargo test -p msx-rom-catalog-import
cargo run -p msx-rom-catalog-import -- --check msx1_cart.xml msx2_cart.xml
```

XML inputs are bounded to 4 MiB each and must match their reviewed SHA-256 pins
and CC0 declarations before parsing. External DTDs are never opened; entities
are limited to the XML built-ins and numeric characters. The parser rejects
malformed XML, duplicate attributes, unknown entity declarations and excessive
nesting/operations. Unknown hardware metadata remains explicitly unsupported.
Generation is sorted and deterministic, including conflicting duplicate hashes.
