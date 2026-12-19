//! Opt-in check of a separately supplied database; no database is bundled.
use msx_software_db::{MAX_DATABASE_BYTES, MapperHint, Profile, SoftwareDatabase};
use std::{fs::File, io::Read, path::PathBuf};

fn digest(hex: &str) -> [u8; 20] {
    let mut output = [0; 20];
    for (byte, hex) in output.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(hex).unwrap(), 16).unwrap();
    }
    output
}

#[test]
#[ignore = "requires explicit MSX_SOFTWARE_DATABASE pointing to a separately supplied softwaredb.xml"]
fn supplied_legacy_database_identifies_translation_and_page_two_golf() {
    let path =
        PathBuf::from(std::env::var_os("MSX_SOFTWARE_DATABASE").expect(
            "set MSX_SOFTWARE_DATABASE to the read-only local XML; a missing asset must fail",
        ));
    let mut bytes = Vec::new();
    File::open(&path)
        .expect("open supplied database")
        .take(MAX_DATABASE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .expect("read supplied database");
    let database = SoftwareDatabase::parse(&bytes).expect("parse complete supplied database");
    assert!(
        database.len() > 8000,
        "unexpectedly incomplete legacy database: {}",
        database.len()
    );
    let metal = database
        .lookup_sha1(digest("1b460026e324ab0bf5935b1be211597e3321a398"))
        .expect("translation must be present");
    assert_eq!(metal.mapper, MapperHint::Profile(Profile::Konami));
    let golf = database
        .lookup_sha1(digest("f8164d3872b5d54eaeafc6de3bb98a472f0c828d"))
        .expect("Golf must be present");
    assert_eq!(
        golf.mapper,
        MapperHint::Plain {
            start_address: Some(0x8000),
            pages: Some(1)
        }
    );
    println!(
        "supplied database: {} exact identities; Metal Gear translation=Konami; Golf=Page2; {} input bytes",
        database.len(),
        bytes.len()
    );
}
