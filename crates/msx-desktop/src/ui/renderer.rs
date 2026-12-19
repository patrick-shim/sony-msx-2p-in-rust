//! Pick a usable surface adapter by capabilities, never by vendor name.
//! A failed device may be skipped only before the session has been created.
use eframe::{NativeOptions, Renderer, egui_wgpu::WgpuSetup};
use std::{
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use wgpu::DeviceType;

fn priority(kind: DeviceType) -> u8 {
    match kind {
        DeviceType::DiscreteGpu => 0,
        DeviceType::IntegratedGpu => 1,
        DeviceType::VirtualGpu => 2,
        DeviceType::Other => 3,
        DeviceType::Cpu => 4,
    }
}

pub(super) fn run(
    options: NativeOptions,
    create: impl Fn(&eframe::CreationContext<'_>) -> super::app::StudioApp,
) -> eframe::Result {
    let count = Arc::new(AtomicUsize::new(0));
    let started = Cell::new(false);
    let mut attempt = 0;
    loop {
        let mut current = options.clone();
        let software = attempt > 0 && attempt >= count.load(Ordering::Relaxed);
        if software {
            // The last-resort CPU scaler needs only an OpenGL window for egui.
            current.renderer = Renderer::Glow;
        } else {
            current.renderer = Renderer::Wgpu;
            let WgpuSetup::CreateNew(setup) = &mut current.wgpu_options.wgpu_setup else {
                unreachable!()
            };
            let count = count.clone();
            setup.native_adapter_selector = Some(Arc::new(move |adapters, surface| {
                let mut choices: Vec<_> = adapters
                    .iter()
                    .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
                    .collect();
                choices.sort_by_key(|a| priority(a.get_info().device_type));
                count.store(choices.len(), Ordering::Relaxed);
                choices
                    .get(attempt)
                    .map(|a| (*a).clone())
                    .ok_or_else(|| "No compatible graphics adapter".into())
            }));
        }
        let result = eframe::run_native(
            "MSX Studio",
            current,
            Box::new(|cc| {
                started.set(true);
                Ok(Box::new(create(cc)))
            }),
        );
        if software || started.get() || !matches!(result, Err(eframe::Error::Wgpu(_))) {
            return result;
        }
        attempt += 1;
    }
}

pub(super) fn device(cc: &eframe::CreationContext<'_>) -> (Option<wgpu::TextureFormat>, String) {
    let Some(state) = &cc.wgpu_render_state else {
        return (None, "CPU scaling · OpenGL display".into());
    };
    let info = state.adapter.get_info();
    let accelerated = info.device_type != DeviceType::Cpu;
    (
        accelerated.then_some(state.target_format),
        format!(
            "{} · {:?} · {}",
            if accelerated { "GPU" } else { "CPU scaling" },
            info.backend,
            info.name
        ),
    )
}

#[test]
fn every_hardware_class_precedes_software_without_a_vendor_list() {
    use DeviceType::*;
    let mut adapters = [Cpu, Other, VirtualGpu, IntegratedGpu, DiscreteGpu];
    adapters.sort_by_key(|d| priority(*d));
    assert_eq!(
        adapters,
        [DiscreteGpu, IntegratedGpu, VirtualGpu, Other, Cpu]
    );
}
