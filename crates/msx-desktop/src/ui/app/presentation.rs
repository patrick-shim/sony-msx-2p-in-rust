use super::*;

impl StudioApp {
    pub(in crate::ui) fn paint_video(
        &mut self,
        ui: &egui::Ui,
        display: egui::Rect,
        frame: &Arc<msx_session::VideoFrame>,
    ) {
        if let Some(format) = self.gpu_format
            && let Some(pack) = self.hd.active_pack()
            && let Some(capture) = self
                .snapshot
                .as_ref()
                .and_then(|s| s.enhanced.clone())
                .filter(|capture| capture.number == frame.number)
        {
            crate::ui::video::gpu::paint_hd(
                ui.painter(),
                display,
                crate::ui::video::gpu::HdRequest {
                    capture,
                    pack: pack.clone(),
                    light: self.hd.light,
                },
                format,
                self.prefs.smooth_scaling,
            );
            return;
        }
        if let Some(format) = self.gpu_format {
            crate::ui::video::gpu::paint(
                ui.painter(),
                display,
                frame.clone(),
                format,
                self.prefs.smooth_scaling,
            );
            return;
        }
        let physical = display.size() * ui.ctx().pixels_per_point();
        // Bound software work and the per-frame texture upload on machines
        // without hardware acceleration. A paused image is uploaded just once.
        let scale = (1440.0 / physical.x.max(1.))
            .min(1080.0 / physical.y.max(1.))
            .min(1.);
        let size = [
            (physical.x * scale).round() as usize,
            (physical.y * scale).round() as usize,
        ];
        let key = (size, self.prefs.smooth_scaling);
        let cached = self.cpu_output == Some(key)
            && self
                .texture_frame
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(frame, old));
        if !cached {
            if !self.renderer_name.is_empty()
                && let Some(image) = crate::ui::video::cpu::scale(frame, size, key.1)
            {
                if let Some(texture) = &mut self.texture {
                    texture.set(image, egui::TextureOptions::LINEAR);
                } else {
                    self.texture = Some(ui.ctx().load_texture(
                        "CPU video",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                self.texture_frame = Some(frame.clone());
                self.cpu_output = Some(key);
            } else {
                // Minimal texture-only path for renderer-independent previews.
                self.cpu_output = None;
                self.update_video_texture(
                    ui.ctx(),
                    frame,
                    crate::ui::video::texture_sampling(physical, [frame.width, frame.height]),
                );
            }
        }
        if let Some(texture) = &self.texture {
            ui.painter().image(
                texture.id(),
                display,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                egui::Color32::WHITE,
            );
        }
    }

    pub(in crate::ui) fn update_video_texture(
        &mut self,
        ctx: &Context,
        frame: &Arc<msx_session::VideoFrame>,
        sampling: crate::ui::video::TextureSampling,
    ) {
        let crate::ui::video::TextureSampling { factors, linear } = sampling;
        if self
            .texture_frame
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, frame))
            && self.texture_scale == factors
            && self.texture_linear == linear
        {
            return;
        }
        let Some(image) =
            crate::ui::video::scaled_rgb(frame.width, frame.height, &frame.pixels, factors)
        else {
            self.notice = Some("Video frame dimensions or pixels are invalid".into());
            return;
        };
        let filter = if linear {
            egui::TextureOptions::LINEAR
        } else {
            egui::TextureOptions::NEAREST
        };
        if let Some(texture) = &mut self.texture {
            texture.set(image, filter);
        } else {
            self.texture = Some(ctx.load_texture("MSX video", image, filter));
        }
        self.texture_frame = Some(Arc::clone(frame));
        self.texture_scale = factors;
        self.texture_linear = linear;
    }
    pub(in crate::ui) fn presentation_frame(&self) -> Option<Arc<msx_session::VideoFrame>> {
        if self
            .snapshot
            .as_ref()
            .is_some_and(|s| !s.powered || !s.running)
        {
            return None;
        }
        self.snapshot
            .as_ref()
            .and_then(|s| s.video.clone())
            .or_else(|| self.completed_frame.clone())
            .or_else(|| self.texture_frame.clone())
    }
}
