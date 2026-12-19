use super::*;
use egui::{Event, Modifiers, RawInput};
use msx_session::VideoFrame;
mod scratch {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/support/temp_workspace.rs"
    ));
}
pub(super) use scratch::TempWorkspace;

impl Drop for StudioApp {
    fn drop(&mut self) {
        if let Some(mut session) = self.session.take() {
            let until = Instant::now() + Duration::from_secs(8);
            while !session.is_finished() && Instant::now() < until {
                let _ = session.send(Command::Shutdown { discard: true });
                std::thread::sleep(Duration::from_millis(2));
            }
            let _ = session.join_finished();
        }
    }
}

pub(super) fn setup() -> (TempWorkspace, Context, StudioApp) {
    let scratch = TempWorkspace::new("desktop-ui");
    let workspace = scratch.path().to_path_buf();
    let ctx = Context::default();
    let mut app = StudioApp::with_output(
        &ctx,
        workspace,
        None,
        Err("No audio device in headless UI test".into()),
        false,
    );
    app.snapshot = Some(app.session.as_ref().unwrap().snapshot());
    (scratch, ctx, app)
}
fn running(app: &StudioApp) -> Snapshot {
    let mut state = (**app.snapshot.as_ref().unwrap()).clone();
    state.running = true;
    state.powered = true;
    state.paused = false;
    state
}
pub(super) fn wait_for_worker(
    app: &StudioApp,
    condition: impl Fn(&Snapshot) -> bool,
) -> Arc<Snapshot> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let state = app.session.as_ref().unwrap().snapshot();
        if condition(&state) {
            return state;
        }
        assert!(
            Instant::now() < deadline,
            "worker did not acknowledge test action: {state:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}
pub(super) fn synthetic_bios(app: &StudioApp) -> PathBuf {
    // Authored zero-filled images satisfy the size-only loader contract.
    // The tests pause the worker, so no BIOS program needs to execute.
    let directory = app.workspace.join("synthetic-bios");
    std::fs::create_dir_all(&directory).unwrap();
    for (name, length) in [
        ("f1xvbios.rom", 32768),
        ("f1xvext.rom", 16384),
        ("f1xvdisk.rom", 16384),
        ("f1xvkdr.rom", 32768),
        ("f1xvkfn.rom", 262144),
        ("f1xvfirm.rom", 1048576),
        ("f1xvmus.rom", 16384),
    ] {
        std::fs::write(directory.join(name), vec![0; length]).unwrap();
    }
    directory
}

mod input;
mod layout;
mod lifecycle;
mod presentation;
