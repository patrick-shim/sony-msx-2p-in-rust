use super::*;

impl StudioApp {
    pub(super) fn route_input(&mut self, ctx: &Context) {
        let focused = ctx.input(|i| i.focused);
        if !focused && self.focused {
            self.prefs.keyboard_capture = false;
            self.release_input();
            if self.prefs.pause_on_focus_loss
                && self
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.running && !s.paused)
            {
                self.auto_paused = self.send(Command::SetPaused(true));
            }
        } else if focused && !self.focused && self.auto_paused && !self.closing && !self.allow_close
        {
            self.send(Command::SetPaused(false));
            self.auto_paused = false;
        }
        self.focused = focused;
        let modal = self.library.visible
            || self.confirmation.is_some()
            || self.session_tools.pending()
            || self.closing
            || self.disk_queue_editor.is_some()
            || self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.pending_cartridge_choice.is_some());
        self.disk_queue_shortcuts(ctx, focused, modal);
        if focused && !modal {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F9)) {
                self.toggle_pause();
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F10)) {
                self.release_input();
                self.send(Command::StepFrame);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F11)) {
                self.toggle_fullscreen(ctx);
            }
        }
        if ctx.input_mut(|i| {
            let pressed = i.key_pressed(Key::F12);
            if pressed {
                i.events
                    .retain(|event| !matches!(event, egui::Event::Key { key: Key::F12, .. }));
            }
            pressed
        }) {
            // The displayed snapshot may predate a queued CTRL restart. Send
            // cancellation even before its acknowledgement, so F12 follows it
            // in command order instead of leaving the boot modifier held.
            self.send(Command::CancelBootControl);
            self.prefs.keyboard_capture = false;
            self.release_input();
        }
        let active = focused
            && !modal
            && !self.disk_shortcut_held
            && !ctx.wants_keyboard_input()
            && self.prefs.keyboard_capture
            && !self.typing_requested
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.running && !s.paused && !s.typing);
        if !active && self.routed_keyboard {
            self.release_input();
        }
        if active {
            let (events, modifiers) = ctx.input(|i| (i.events.clone(), i.modifiers));
            for event in events {
                if let egui::Event::Paste(text) = &event {
                    self.type_text(text.clone());
                    break;
                } else {
                    let edges = self.keyboard.handle_event(&event);
                    if !self.deliver_edges(edges) {
                        return;
                    }
                }
            }
            if !self.typing_requested {
                let edges = self.keyboard.sync_modifiers(modifiers);
                self.deliver_edges(edges);
                self.routed_keyboard = true;
            }
        }
        self.gamepads.poll();
        let physical = self.gamepads.states();
        for (port, hardware) in physical.into_iter().enumerate() {
            // Paste can begin a typing sequence after `active` was computed.
            let state = if active && !self.typing_requested {
                if port == 0 {
                    merge_joysticks(hardware, self.keyboard.joystick())
                } else {
                    hardware
                }
            } else {
                JoystickState::default()
            };
            if state != self.sent_pads[port]
                && self.send(Command::Joystick {
                    port: port as u8 + 1,
                    state,
                })
            {
                self.sent_pads[port] = state;
            }
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if focused && !modal {
            self.handle_media_drop(&dropped);
        }
    }
}
