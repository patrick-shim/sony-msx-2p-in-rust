//! Source-independent workspace selection and create-only asset bootstrap.
//! Installation files are inputs; settings, media and batteries belong to the
//! selected writable workspace. Existing files are never repaired or replaced.
mod bootstrap;
mod locator;
use bootstrap::bootstrap;
use locator::remembered_workspace;
use sony_msx::machine::BiosImages;
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct StartupContext {
    pub executable: PathBuf,
    pub current_directory: PathBuf,
    /// Parent of the default MSX Studio data directory (LOCALAPPDATA on Windows).
    pub user_data_directory: Option<PathBuf>,
    pub protected_directories: Vec<PathBuf>,
}
impl StartupContext {
    pub fn from_environment() -> io::Result<Self> {
        #[cfg(windows)]
        let user_data_directory = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        #[cfg(target_os = "macos")]
        let user_data_directory = std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library/Application Support"));
        #[cfg(not(any(windows, target_os = "macos")))]
        let user_data_directory = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            });
        let mut protected_directories = vec![PathBuf::from("D:/Desktop/sony-msx-hbf1xv-codex")];
        for name in [
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "WINDIR",
        ] {
            if let Some(path) = std::env::var_os(name) {
                protected_directories.push(path.into());
            }
        }
        Ok(Self {
            executable: std::env::current_exe()?,
            current_directory: std::env::current_dir()?,
            user_data_directory,
            protected_directories,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceOrigin {
    Explicit,
    Remembered,
    Portable,
    PerUser,
}
#[derive(Debug)]
pub struct StartupWorkspace {
    pub path: PathBuf,
    pub origin: WorkspaceOrigin,
    pub warnings: Vec<String>,
}

fn absolute(path: &Path, cwd: &Path) -> io::Result<PathBuf> {
    let joined = if path.is_absolute() {
        path.to_owned()
    } else {
        cwd.join(path)
    };
    let mut clean = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !clean.pop() {
                    return Err(io::Error::other("workspace path escapes its root"));
                }
            }
            other => clean.push(other.as_os_str()),
        }
    }
    if !clean.is_absolute() {
        return Err(io::Error::other(
            "workspace must resolve to an absolute directory",
        ));
    }
    Ok(clean)
}
fn canonical_future(path: &Path) -> io::Result<PathBuf> {
    let mut ancestor = path;
    let mut missing = Vec::new();
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(
                    ancestor
                        .file_name()
                        .ok_or_else(|| io::Error::other("workspace has no existing parent"))?
                        .to_owned(),
                );
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| io::Error::other("workspace has no existing parent"))?;
            }
            Err(error) => return Err(error),
        }
    }
    let mut result = ancestor.canonicalize()?;
    for name in missing.into_iter().rev() {
        result.push(name);
    }
    Ok(result)
}
fn check_root(
    path: &Path,
    context: &StartupContext,
    installation: Option<&Path>,
) -> io::Result<()> {
    for protected in context
        .protected_directories
        .iter()
        .map(PathBuf::as_path)
        .chain(installation)
    {
        if let Ok(protected) = canonical_future(&absolute(protected, &context.current_directory)?)
            && path.starts_with(protected)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Choose a writable data workspace, not an installation or read-only reference directory",
            ));
        }
    }
    for ancestor in path.ancestors() {
        if ancestor
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("sony-msx-hbf1xv-codex"))
            || ancestor.join("CMakeLists.txt").is_file() && ancestor.join("src/main.cpp").is_file()
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "The C++ reference is read only and cannot be a Rust data workspace",
            ));
        }
    }
    if path.exists() && (!path.is_dir() || path.metadata()?.permissions().readonly()) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Workspace is not a writable directory",
        ));
    }
    Ok(())
}
fn portable(path: &Path) -> bool {
    BiosImages::FILES.iter().all(|(name, size)| {
        fs::metadata(path.join("local/bios").join(name))
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() == *size as u64)
    })
}

// Treat the entire signed app as read-only, even if the resources are incomplete.
fn app_bundle(exe_dir: &Path) -> Option<&Path> {
    let contents = exe_dir.parent()?;
    let app = contents.parent()?;
    (exe_dir.ends_with("MacOS")
        && contents.ends_with("Contents")
        && app
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app")))
    .then_some(app)
}

/// Explicit selection wins over the installer-owned locator. A broken locator
/// fails visibly rather than switching to an empty workspace. Installed assets
/// outrank an unrelated repository CWD; existing files are never overwritten.
pub fn prepare_workspace(
    explicit: Option<&Path>,
    context: &StartupContext,
) -> io::Result<StartupWorkspace> {
    let executable = canonical_future(&absolute(&context.executable, &context.current_directory)?)?;
    let exe_dir = executable
        .parent()
        .ok_or_else(|| io::Error::other("executable has no parent"))?;
    let app = app_bundle(exe_dir);
    let assets = match app {
        Some(root) => root.join("Contents/Resources/assets"),
        None => exe_dir.join("assets"),
    };
    let bundled = assets.is_dir();
    let installation = app.or(bundled.then_some(exe_dir));
    let selection = if let Some(explicit) = explicit {
        let path = canonical_future(&absolute(explicit, &context.current_directory)?)?;
        if !bundled && !path.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "--workspace directory does not exist and no bundled assets are available",
            ));
        }
        (path, WorkspaceOrigin::Explicit)
    } else if let Some(path) = remembered_workspace(exe_dir, context, installation)? {
        (path, WorkspaceOrigin::Remembered)
    } else if installation.is_none()
        && portable(exe_dir)
        && check_root(exe_dir, context, None).is_ok()
    {
        (exe_dir.to_owned(), WorkspaceOrigin::Portable)
    } else if installation.is_none()
        && exe_dir
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("dist"))
        && let Some(parent) = exe_dir.parent()
        && portable(parent)
        && check_root(parent, context, None).is_ok()
    {
        (parent.to_owned(), WorkspaceOrigin::Portable)
    } else if !bundled
        && app.is_none()
        && context.current_directory.join("Cargo.toml").is_file()
        && portable(&context.current_directory)
        && check_root(&context.current_directory, context, None).is_ok()
    {
        (
            context.current_directory.canonicalize()?,
            WorkspaceOrigin::Portable,
        )
    } else {
        let user_data = context.user_data_directory.as_deref().filter(|path| path.is_absolute())
            .ok_or_else(|| io::Error::other("Per-user data directory is unavailable; use --workspace with a writable data directory"))?;
        let base = canonical_future(user_data)?;
        let path = canonical_future(&base.join("MSX Studio"))?;
        if !path.starts_with(&base) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "User-data workspace resolves outside its per-user directory; select it explicitly with --workspace",
            ));
        }
        (path, WorkspaceOrigin::PerUser)
    };
    check_root(&selection.0, context, installation)?;
    for relative in DATA_DIRECTORIES {
        preflight_directory(&selection.0, relative, context, installation)?;
    }
    fs::create_dir_all(&selection.0)?;
    let path = selection.0.canonicalize()?;
    check_root(&path, context, installation)?;
    let mut result = StartupWorkspace {
        path,
        origin: selection.1,
        warnings: Vec::new(),
    };
    ensure_data_directories(&result.path, context, installation)?;
    if bundled {
        bootstrap(&assets, &mut result)?;
    } else if result.origin == WorkspaceOrigin::PerUser {
        result.warnings.push("Bundled firmware assets were not found beside the application. Select your Sony BIOS directory to boot.".into());
    }
    Ok(result)
}

const DATA_DIRECTORIES: [&str; 9] = [
    "local/bios",
    "local/catalogs",
    "local/saves",
    "local/states",
    "local/settings",
    "local/disks",
    "roms/fmpac",
    "disks",
    "artifacts",
];
fn checked_data_directory(
    root: &Path,
    path: &Path,
    context: &StartupContext,
    installation: Option<&Path>,
) -> io::Result<PathBuf> {
    let canonical = canonical_future(path)?;
    if !canonical.starts_with(root) || canonical.exists() && !canonical.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Workspace directory link resolves outside the selected data workspace",
        ));
    }
    check_root(&canonical, context, installation)?;
    Ok(canonical)
}
fn preflight_directory(
    root: &Path,
    relative: &str,
    context: &StartupContext,
    installation: Option<&Path>,
) -> io::Result<()> {
    let mut path = root.to_owned();
    for component in Path::new(relative).components() {
        path.push(component);
        // Continue through missing prefixes: a later, not-yet-created child may
        // itself be a declared protected root.
        checked_data_directory(root, &path, context, installation)?;
    }
    Ok(())
}
fn ensure_data_directories(
    root: &Path,
    context: &StartupContext,
    installation: Option<&Path>,
) -> io::Result<()> {
    for relative in DATA_DIRECTORIES {
        preflight_directory(root, relative, context, installation)?;
    }
    for relative in DATA_DIRECTORIES {
        let mut path = root.to_owned();
        for component in Path::new(relative).components() {
            path.push(component);
            // Recheck immediately before mkdir as well as during the complete
            // preflight; a previously missing prefix may now be a junction.
            checked_data_directory(root, &path, context, installation)?;
            match fs::create_dir(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            checked_data_directory(root, &path, context, installation)?;
        }
    }
    Ok(())
}
