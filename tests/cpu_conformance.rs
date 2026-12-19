use sony_msx::validation::CpmHost;
use std::{io, path::Path};

fn conformance(name: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("local/exercisers")
        .join(name);
    let image =
        std::fs::read(path).expect("run tools/import-reference.ps1 to supply the CPU exercisers");
    let result = CpmHost::load(&image)
        .unwrap()
        .run(40_000_000_000, &mut io::sink())
        .unwrap();
    assert!(result.conformance_passed(67), "{result:?}");
}
#[test]
#[ignore = "billions of instructions; run cargo test --release --test cpu_conformance -- --ignored"]
fn zexdoc_all_67_groups() {
    conformance("zexdoc.com");
}
#[test]
#[ignore = "billions of instructions; run cargo test --release --test cpu_conformance -- --ignored"]
fn zexall_all_67_groups() {
    conformance("zexall.com");
}
