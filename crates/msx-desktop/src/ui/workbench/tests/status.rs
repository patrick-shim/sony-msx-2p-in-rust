use super::*;

#[test]
fn footer_error_details_and_dismiss_fit_without_hiding_unsaved_media() {
    for size in [egui::vec2(900.0, 600.0), egui::vec2(3440.0, 1440.0)] {
        let (_scratch, ctx, mut app) = headless(true);
        let message = format!(
            "Save failed: {}",
            "a long path and an actionable explanation; ".repeat(20)
        );
        app.notice = Some(message.clone());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            )
        });
        let controls = controls(&output);
        let details = *matching(&controls, &["Details"])[0];
        let dismiss = *matching(&controls, &["Dismiss"])[0];
        assert!(screen.contains_rect(details) && screen.contains_rect(dismiss));
        assert!(!details.intersects(dismiss));
        let text = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == message => Some(text),
                _ => None,
            })
            .unwrap();
        assert!(
            text.galley.elided,
            "long status remains a compact single line"
        );
        assert!(text.visual_bounding_rect().right() < details.left());
        for pressed in [true, false] {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events: vec![
                        egui::Event::PointerMoved(dismiss.center()),
                        egui::Event::PointerButton {
                            pos: dismiss.center(),
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            );
        }
        assert!(app.notice.is_none());
        assert!(
            app.snapshot.as_ref().unwrap().disk.as_ref().unwrap().dirty,
            "dismissing a notice must never discard the disk"
        );
    }
}

#[test]
fn power_off_darkens_hardware_lamps_but_keeps_media_names_and_host_errors() {
    let (_scratch, ctx, mut app) = headless(true);
    let state = Arc::make_mut(app.snapshot.as_mut().unwrap());
    state.powered = false;
    state.running = false;
    state.trace_enabled = true;
    state.boot_control = true;
    state.devices.caps_led = true;
    state.devices.kana_led = true;
    state.devices.disk_present = true;
    state.devices.disk_motor = true;
    state.devices.disk_busy = true;
    state.disk.as_mut().unwrap().write_protected = true;
    app.routed_keyboard = true;
    app.notice = Some("Controlled host error".into());
    let output = (0..3).fold(egui::FullOutput::default(), |_, _| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 600.0),
                )),
                ..Default::default()
            },
            |ctx| app.draw(ctx),
        )
    });
    let names: Vec<_> = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter_map(|(_, node)| node.value())
        .collect();
    for label in [
        "PWR", "RUN", "PAUSE", "I/O", "AUDIO", "KEYS", "CAPS", "KANA", "BOOT", "REC", "DISK",
        "MOTOR", "READ", "WRITE", "LOCK", "DIRTY", "ROM", "SRAM", "AUTO",
    ] {
        let matching: Vec<_> = names
            .iter()
            .filter(|name| name.starts_with(&format!("{label}: ")))
            .collect();
        assert!(!matching.is_empty(), "missing hardware lamp {label}");
        assert!(
            matching.iter().all(|name| name.ends_with(": off")),
            "{label} still lit while off"
        );
    }
    assert!(names.contains(&"ERR: blinking"));
    let text: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect();
    assert!(text.iter().any(|text| text.contains("floppy disk image")));
    assert!(text.iter().any(|text| text.contains("cartridge filename")));
    assert!(text.contains(&"Controlled host error"));
}

#[test]
fn boot_status_yields_to_the_actual_prompt_and_never_hides_a_notice() {
    let (_scratch, _ctx, mut app) = headless(true);
    let state = Arc::make_mut(app.snapshot.as_mut().unwrap());
    state.paused = false;
    state.status = "Booting Sony firmware".into();
    state.screen_text = "MSX BASIC version 3.0\n  Ok   \n".into();
    app.notice = None;
    assert_eq!(app.message(), "MSX BASIC ready");
    app.notice = Some("Save failed".into());
    assert_eq!(app.message(), "Save failed");
}
