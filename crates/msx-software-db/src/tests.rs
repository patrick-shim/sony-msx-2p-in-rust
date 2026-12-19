use super::*;

const FIRST: &str = "0123456789abcdef0123456789abcdef01234567";
const SECOND: &str = "fedcba9876543210fedcba9876543210fedcba98";

fn legacy(payload: &str) -> Result<SoftwareDatabase, DatabaseError> {
    SoftwareDatabase::parse(format!("<softwaredb><software><title>Authored &amp; synthetic</title><dump>{payload}</dump></software></softwaredb>").as_bytes())
}

fn typed(kind: &str) -> MapperHint {
    legacy(&format!(
        "<megarom><type>{kind}</type><hash>{FIRST}</hash></megarom>"
    ))
    .unwrap()
    .lookup_sha1(hash(FIRST).unwrap())
    .unwrap()
    .mapper
    .clone()
}

#[test]
fn legacy_megarom_and_rom_defaults_are_distinct() {
    let db = legacy(&format!(
        "<megarom><type>Konami</type><hash>{FIRST}</hash></megarom>"
    ))
    .unwrap();
    let entry = db.lookup_sha1(hash(FIRST).unwrap()).unwrap();
    assert_eq!(entry.title, "Authored & synthetic");
    assert_eq!(entry.source_type, "Konami");
    assert_eq!(entry.mapper, MapperHint::Profile(Profile::Konami));
    assert_eq!(entry.rom_bytes, None);
    assert_eq!(db.len(), 1);
    assert!(!db.is_empty());
    assert!(db.lookup_sha1([0; 20]).is_none());
    assert_eq!(
        legacy(&format!("<rom><hash>{FIRST}</hash></rom>"))
            .unwrap()
            .lookup_sha1(hash(FIRST).unwrap())
            .unwrap()
            .mapper,
        MapperHint::Mirrored {
            start_address: None
        }
    );
    assert!(matches!(
        legacy(&format!("<megarom><hash>{FIRST}</hash></megarom>"))
            .unwrap()
            .lookup_sha1(hash(FIRST).unwrap())
            .unwrap()
            .mapper,
        MapperHint::Unsupported(_)
    ));
}

#[test]
fn modern_attributes_and_optional_length_preserve_unicode_metadata() {
    let text = format!(
        "\u{feff}<?xml version='1.0'?><!DOCTYPE softwaredb SYSTEM 'never-open.dtd'><softwaredb><![CDATA[Credits & <literal>]]><software title='日本語 &#x2605;'><notes>unknown metadata</notes><rom sha1='{FIRST}' type='ASCII16' size='0x20000'/></software></softwaredb>"
    );
    let db = SoftwareDatabase::parse(text.as_bytes()).unwrap();
    let entry = db.lookup_sha1(hash(FIRST).unwrap()).unwrap();
    assert_eq!(entry.title, "日本語 ★");
    assert_eq!(entry.rom_bytes, Some(131072));
    assert_eq!(entry.mapper, MapperHint::Profile(Profile::Ascii16));
}

#[test]
fn fixed_page_layouts_preserve_address_and_page_count() {
    for (kind, start, pages) in [
        ("Page0", 0, 1),
        ("Page1", 0x4000, 1),
        ("page2", 0x8000, 1),
        ("Page3", 0xc000, 1),
        ("Page01", 0, 2),
        ("Page12", 0x4000, 2),
        ("Page23", 0x8000, 2),
        ("Page012", 0, 3),
        ("Page123", 0x4000, 3),
        ("Page0123", 0, 4),
    ] {
        assert_eq!(
            typed(kind),
            MapperHint::Plain {
                start_address: Some(start),
                pages: Some(pages)
            }
        );
    }
    let db = legacy(&format!(
        "<rom><start>0x4000</start><type>Normal</type><hash>{FIRST}</hash></rom>"
    ))
    .unwrap();
    assert_eq!(
        db.lookup_sha1(hash(FIRST).unwrap()).unwrap().mapper,
        MapperHint::Plain {
            start_address: Some(0x4000),
            pages: None
        }
    );
    assert_eq!(
        typed("Normal"),
        MapperHint::Plain {
            start_address: None,
            pages: None
        }
    );
    let conflicting = legacy(&format!(
        "<rom><start>0x4000</start><type>Page2</type><hash>{FIRST}</hash></rom>"
    ))
    .unwrap();
    assert!(matches!(
        conflicting
            .lookup_sha1(hash(FIRST).unwrap())
            .unwrap()
            .mapper,
        MapperHint::Unsupported(_)
    ));
}

#[test]
fn special_sram_and_mirrored_origins_are_not_approximated() {
    for kind in ["ASCII8SRAM32", "YAMANOOTO", "new-unknown-board"] {
        assert!(matches!(typed(kind), MapperHint::Unsupported(_)), "{kind}");
    }
    for (kind, expected) in [
        ("ASCII8SRAM2", Profile::Ascii8Sram2),
        ("ASCII8SRAM8", Profile::Ascii8Sram8),
        ("KoeiSRAM32", Profile::Ascii8Sram32),
        ("KoeiSRAM8", Profile::KoeiSram8),
        ("Wizardry", Profile::WizardrySram8),
        ("GameMaster2", Profile::GameMaster2),
        ("RType", Profile::RType),
        ("Snatcher", Profile::Snatcher),
        ("SDSnatcher", Profile::SdSnatcher),
        ("SCC-I", Profile::SccI128),
        ("ASCII16SRAM2", Profile::Ascii16Sram2),
        ("ASCII16SRAM8", Profile::Ascii16Sram8),
        ("GenericKonami", Profile::Generic8k),
    ] {
        assert_eq!(typed(kind), MapperHint::Profile(expected));
    }
    let offset = legacy(&format!(
        "<rom><type>Mirrored</type><start>0x4000</start><hash>{FIRST}</hash></rom>"
    ))
    .unwrap();
    assert_eq!(
        offset.lookup_sha1(hash(FIRST).unwrap()).unwrap().mapper,
        MapperHint::Mirrored {
            start_address: Some(0x4000)
        }
    );
}

#[test]
fn mirrored_metadata_preserves_omitted_explicit_and_composed_origins() {
    assert_eq!(
        typed("Mirrored"),
        MapperHint::Mirrored {
            start_address: None
        }
    );
    for (kind, address) in [
        ("Mirrored0000", 0),
        ("Mirrored4000", 0x4000),
        ("Mirrored8000", 0x8000),
        ("MirroredC000", 0xc000),
    ] {
        assert_eq!(
            typed(kind),
            MapperHint::Mirrored {
                start_address: Some(address)
            }
        );
    }
    let zero = legacy(&format!("<rom><start>0</start><hash>{FIRST}</hash></rom>")).unwrap();
    assert_eq!(
        zero.lookup_sha1(hash(FIRST).unwrap()).unwrap().mapper,
        MapperHint::Mirrored {
            start_address: Some(0)
        }
    );
    let conflict = legacy(&format!(
        "<rom><type>Mirrored4000</type><start>0x8000</start><hash>{FIRST}</hash></rom>"
    ))
    .unwrap();
    assert!(matches!(
        conflict.lookup_sha1(hash(FIRST).unwrap()).unwrap().mapper,
        MapperHint::Unsupported(_)
    ));
}

#[test]
fn duplicate_conflicts_are_deterministic_and_cannot_be_overwritten() {
    let part = |kind: &str| {
        format!("<dump><megarom><type>{kind}</type><hash>{FIRST}</hash></megarom></dump>")
    };
    let build = |parts: &str| {
        SoftwareDatabase::parse(
            format!(
                "<softwaredb><software><title>Duplicate</title>{parts}</software></softwaredb>"
            )
            .as_bytes(),
        )
        .unwrap()
    };
    let a = build(&(part("ASCII8") + &part("Konami") + &part("ASCII8")));
    let b = build(&(part("Konami") + &part("ASCII8") + &part("ASCII8")));
    assert_eq!(
        a.lookup_sha1(hash(FIRST).unwrap()),
        b.lookup_sha1(hash(FIRST).unwrap())
    );
    assert!(matches!(
        a.lookup_sha1(hash(FIRST).unwrap()).unwrap().mapper,
        MapperHint::Unsupported(_)
    ));
    let same = build(&(part("Konami") + &part("Konami")));
    assert_eq!(same.len(), 1);
    assert_eq!(
        same.lookup_sha1(hash(FIRST).unwrap()).unwrap().mapper,
        MapperHint::Profile(Profile::Konami)
    );
    let sizes = format!(
        "<softwaredb><software title='Size'><rom sha1='{FIRST}' type='Konami' size='131072'/><rom sha1='{FIRST}' type='Konami' size='262144'/></software></softwaredb>"
    );
    assert!(matches!(
        SoftwareDatabase::parse(sizes.as_bytes())
            .unwrap()
            .lookup_sha1(hash(FIRST).unwrap())
            .unwrap()
            .mapper,
        MapperHint::Unsupported(_)
    ));
}

#[test]
fn malformed_known_fields_and_structure_fail_instead_of_partial_loading() {
    for payload in [
        format!("<rom><hash>{FIRST}</hash><hash>{SECOND}</hash></rom>"),
        format!("<rom><type>Konami</type><type>ASCII8</type><hash>{FIRST}</hash></rom>"),
        format!("<rom><remark><hash>{FIRST}</hash></remark></rom>"),
        "<rom><hash>not-a-hash</hash></rom>".into(),
        format!("<rom><hash algo='md5'>{FIRST}</hash></rom>"),
        format!("<rom><start>0x10000</start><hash>{FIRST}</hash></rom>"),
        format!("<rom><size>0</size><hash>{FIRST}</hash></rom>"),
        "<rom><type>Konami</type></rom>".into(),
        format!("<rom><type><hidden>Konami</hidden></type><hash>{FIRST}</hash></rom>"),
    ] {
        assert!(legacy(&payload).is_err(), "{payload}");
    }
    for text in [
        "",
        "<wrong/>",
        "<softwaredb/><softwaredb/>",
        "<softwaredb><dump/></softwaredb>",
        "<!DOCTYPE softwaredb [<!ENTITY boom 'bad'>]><softwaredb/>",
    ] {
        assert!(SoftwareDatabase::parse(text.as_bytes()).is_err(), "{text}");
    }
}

#[test]
fn oversized_metadata_is_rejected_before_it_can_be_cloned_per_dump() {
    let dumps = format!("<rom sha1='{FIRST}' type='Konami'/>").repeat(100);
    let title = "語".repeat(MAX_TITLE_BYTES / 3 + 1);
    let text = format!("<softwaredb><software title='{title}'>{dumps}</software></softwaredb>");
    assert!(
        SoftwareDatabase::parse(text.as_bytes())
            .unwrap_err()
            .to_string()
            .contains("1024")
    );
    let text = format!(
        "<softwaredb><software title='Small'><rom sha1='{FIRST}' type='{}'/></software></softwaredb>",
        "x".repeat(MAX_TYPE_BYTES + 1)
    );
    assert!(
        SoftwareDatabase::parse(text.as_bytes())
            .unwrap_err()
            .to_string()
            .contains("128")
    );
    assert!(SoftwareDatabase::parse(&vec![b' '; MAX_DATABASE_BYTES + 1]).is_err());
    assert!(SoftwareDatabase::parse(&[0xff]).is_err());
    assert!(
        SoftwareDatabase::parse(b"<softwaredb/>")
            .unwrap()
            .is_empty()
    );
}
