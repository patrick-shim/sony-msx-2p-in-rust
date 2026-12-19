#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

fn main() {
    if let Err(error) = msx_desktop::ui::run() {
        if std::env::args_os().any(|arg| arg == "--initialize-workspace") {
            eprintln!("{error}");
            std::process::exit(1);
        }
        rfd::MessageDialog::new()
            .set_title("MSX Studio could not start")
            .set_description(error.to_string())
            .set_level(rfd::MessageLevel::Error)
            .show();
        eprintln!("{error}");
    }
}
