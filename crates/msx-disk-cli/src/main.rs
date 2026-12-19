#![forbid(unsafe_code)]
use std::{
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

fn main() -> ExitCode {
    let result = msx_disk_cli::parse(std::env::args_os().skip(1)).and_then(|command| {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut output = io::stdout().lock();
        msx_disk_cli::execute(command, &workspace, &mut output)?;
        output.flush().map_err(msx_disk_cli::output_error)
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr().lock(), "msx-disk: {error}");
            ExitCode::from(error.code)
        }
    }
}
