use sony_msx::audio::{AudioSystem, capture::CaptureConfig, live::PcmQueue, mixer::MixConfig};
fn tone() -> AudioSystem {
    let mut audio = AudioSystem::new(
        48_000,
        MixConfig {
            dc_block: false,
            ..Default::default()
        },
    )
    .unwrap();
    audio
        .configure_capture(Some(CaptureConfig {
            max_samples: 20_000,
            ..Default::default()
        }))
        .unwrap();
    for (register, value) in [(0, 37), (1, 0), (7, 0x3e), (8, 15)] {
        audio.psg_select(register, 0);
        audio.psg_write(value, 0);
    }
    audio
}
#[test]
fn live_overflow_contention_and_attachment_never_change_capture_or_hardware() {
    let mut plain = tone();
    let mut live = tone();
    let queue = PcmQueue::new(32).unwrap();
    live.set_live_queue(Some(queue.clone()));
    for now in [1000, 5000, 10000, 200000, 350000] {
        plain.advance_to(now);
        live.advance_to(now);
        let mut output = [0; 17];
        queue.pull(&mut output);
    }
    assert_eq!(plain.snapshot(), live.snapshot());
    assert_eq!(
        plain.capture().unwrap().samples(),
        live.capture().unwrap().samples()
    );
    assert!(queue.metrics().dropped > 0);
    live.set_live_queue(None);
    assert_eq!(queue.metrics().queued, 0);
    plain.advance_to(400000);
    live.advance_to(400000);
    assert_eq!(
        plain.capture().unwrap().samples(),
        live.capture().unwrap().samples()
    );
}
#[test]
fn queue_pcm_matches_capture_exactly_without_a_capture_dependency() {
    let mut audio = tone();
    let queue = PcmQueue::new(1024).unwrap();
    audio.set_live_queue(Some(queue.clone()));
    audio.advance_to(50000);
    let expected = audio.capture().unwrap().samples();
    let mut actual = vec![0; expected.len()];
    assert_eq!(queue.pull(&mut actual), expected.len());
    assert_eq!(actual, expected);
    assert!(actual.iter().any(|&value| value != 0));
    audio.configure_capture(None).unwrap();
    audio.advance_to(51000);
    assert!(queue.metrics().queued > 0);
    audio.reset(51000);
    assert_eq!(queue.metrics().queued, 0);
    let mut stale = [1; 64];
    assert_eq!(queue.pull(&mut stale), 0);
    assert_eq!(stale, [0; 64]);
}
