//! Native workbench presentation. The UI sends bounded commands and reads
//! immutable snapshots; it never owns or locks a running emulated machine.
mod activity;
mod app;
mod branding;
mod cassette;
mod controls;
mod dialogs;
mod disk_queue;
mod glyphs;
mod hd;
mod indicators;
mod library;
mod media_bays;
mod media_drop;
mod renderer;
mod rom_choice;
mod session_controls;
mod theme;
pub(crate) use theme::action;
pub mod video;
mod workbench;

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let mut workspace = None;
    let mut initialize = false;
    let mut smoke_seconds = None;
    let mut window_title = format!("MSX Studio {} · Sony HB-F1XV", env!("CARGO_PKG_VERSION"));
    while let Some(argument) = arguments.next() {
        if argument == "--workspace" {
            workspace = Some(std::path::PathBuf::from(
                arguments.next().ok_or("--workspace needs a directory")?,
            ));
        } else if argument == "--initialize-workspace" {
            initialize = true;
        } else if argument == "--window-title" {
            window_title = arguments
                .next()
                .ok_or("--window-title needs a title")?
                .to_string_lossy()
                .into_owned();
        } else if argument == "--smoke-seconds" {
            smoke_seconds = Some(
                arguments
                    .next()
                    .ok_or("--smoke-seconds needs a value")?
                    .to_string_lossy()
                    .parse::<u64>()?,
            );
        } else if argument == "--help" {
            println!(
                "sony-msx-desktop [--workspace DIRECTORY] [--initialize-workspace] [--window-title TITLE] [--smoke-seconds N]"
            );
            return Ok(());
        } else {
            return Err(format!("unknown option {}", argument.to_string_lossy()).into());
        }
    }
    let startup = crate::startup::prepare_workspace(
        workspace.as_deref(),
        &crate::startup::StartupContext::from_environment()?,
    )?;
    if initialize {
        // Installers can provision a user without launching graphics or audio.
        for warning in startup.warnings {
            eprintln!("{warning}");
        }
        return Ok(());
    }
    let workspace = startup.path;
    let startup_warning = (!startup.warnings.is_empty()).then(|| startup.warnings.join("\n"));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(window_title)
            .with_icon(theme::icon())
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([900.0, 600.0]),
        vsync: true,
        ..Default::default()
    };
    renderer::run(options, |cc| {
        let mut application = app::StudioApp::new(cc, workspace.clone(), smoke_seconds);
        if let Some(warning) = startup_warning.clone() {
            application.notice = Some(match application.notice.take() {
                Some(existing) => format!("{warning}\n{existing}"),
                None => warning,
            });
        }
        application
    })?;
    Ok(())
}
