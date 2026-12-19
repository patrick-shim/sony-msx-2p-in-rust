use msx_cassette_image::{Baud, CAS_MARKER, CLOCK_HZ, TapeFormat, TapeImage};

fn sample_cas() -> Vec<u8> {
    let mut bytes = CAS_MARKER.to_vec();
    bytes.extend_from_slice(&[0xd0; 10]);
    bytes.extend_from_slice(b"PROBE ");
    bytes.extend_from_slice(&CAS_MARKER);
    bytes.extend_from_slice(&[0x00, 0xc1, 0x02, 0xc1, 0x00, 0xc1, 0x00, 0x55, 0xff]);
    bytes
}

#[test]
fn cas_framing_has_exact_rational_clock_and_fast_baud_halves_signal_time() {
    let bytes = sample_cas();
    let slow = TapeImage::from_cas(&bytes, Baud::B1200).unwrap();
    let fast = TapeImage::from_cas(&bytes, Baud::B2400).unwrap();
    assert_eq!(slow.format(), TapeFormat::Cas);
    // Both formats retain the same 2+1 seconds silence and 1 second tail.
    let silence = CLOCK_HZ * 4;
    assert!(
        (slow.duration_cycles() - silence).abs_diff((fast.duration_cycles() - silence) * 2) <= 2
    );
    assert!(
        slow.spans()
            .windows(2)
            .all(|pair| pair[0].end_cycle < pair[1].end_cycle)
    );
    // One complete header leader is exactly 16000/2400 seconds.
    assert!(
        slow.spans()
            .iter()
            .any(|span| span.end_cycle == CLOCK_HZ * 2 + CLOCK_HZ * 16000 / 2400)
    );
    assert!(slow.level_at(slow.duration_cycles()));
}

#[test]
fn pcm_roundtrip_preserves_edges_to_one_sample_and_handles_both_signal_polarities() {
    let image = TapeImage::from_levels([(true, 10000), (false, 5000), (true, 11000)]).unwrap();
    let wav = image.to_wav(44100).unwrap();
    let decoded = TapeImage::from_wav(&wav).unwrap();
    assert_eq!(decoded.format(), TapeFormat::Wav);
    for cycle in [0, 5000, 10500, 14000, 15500, 20000] {
        assert_eq!(image.level_at(cycle), decoded.level_at(cycle));
    }
    assert!(
        decoded.duration_cycles().abs_diff(image.duration_cycles()) <= CLOCK_HZ.div_ceil(44100)
    );
}

#[test]
fn malformed_chunks_cas_and_bounds_never_create_a_partial_image() {
    assert!(TapeImage::from_cas(b"not a tape", Baud::B1200).is_err());
    assert!(TapeImage::from_cas(&CAS_MARKER, Baud::B1200).is_err());
    assert!(TapeImage::from_levels([(true, 0)]).is_err());
    assert!(TapeImage::from_levels([(true, u64::MAX)]).is_err());
    let wav = TapeImage::from_levels([(true, 10000)])
        .unwrap()
        .to_wav(48000)
        .unwrap();
    for length in 0..wav.len() {
        assert!(TapeImage::from_wav(&wav[..length]).is_err());
    }
    for (offset, value) in [(20, 3), (22, 3), (32, 0), (34, 24)] {
        let mut bad = wav.clone();
        bad[offset] = value;
        assert!(TapeImage::from_wav(&bad).is_err(), "field {offset}");
    }
}

#[test]
fn invalid_pcm_fields_are_rejected_before_derived_alignment_arithmetic() {
    let wav = TapeImage::from_levels([(true, 1000)])
        .unwrap()
        .to_wav(48000)
        .unwrap();
    for (channels, bits) in [(u16::MAX, u16::MAX), (u16::MAX, 16), (2, u16::MAX), (0, 0)] {
        let mut bad = wav.clone();
        bad[22..24].copy_from_slice(&channels.to_le_bytes());
        bad[34..36].copy_from_slice(&bits.to_le_bytes());
        assert!(
            TapeImage::from_wav(&bad).is_err(),
            "invalid PCM channels={channels}, bits={bits} must return a format error"
        );
    }
}
