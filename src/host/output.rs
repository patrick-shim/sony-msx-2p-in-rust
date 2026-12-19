//! Host output is confined to workspace artifacts. Existing files are never
//! overwritten, protecting both reference files and earlier debugging evidence.
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Component, Path, PathBuf},
};

fn normalized(path: &Path) -> io::Result<PathBuf> {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    return Err(io::Error::other("output escapes its root"));
                }
            }
            other => result.push(other.as_os_str()),
        }
    }
    Ok(result)
}

// Windows canonicalize() adds a verbatim prefix, whereas a user supplied
// absolute path usually lacks it. Compare both using the same representation.
fn comparable(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => match prefix.kind() {
                std::path::Prefix::VerbatimDisk(drive) => {
                    result.push(format!("{}:", char::from(drive)))
                }
                std::path::Prefix::VerbatimUNC(server, share) => {
                    result.push("\\\\");
                    result.push(server);
                    result.push(share);
                }
                _ => result.push(component.as_os_str()),
            },
            other => result.push(other.as_os_str()),
        }
    }
    result
}

pub fn artifact_path(requested: &Path) -> io::Result<PathBuf> {
    let workspace = comparable(&Path::new(env!("CARGO_MANIFEST_DIR")).canonicalize()?);
    let root = workspace.join("artifacts");
    let candidate = normalized(&comparable(&if requested.is_absolute() {
        requested.to_owned()
    } else {
        workspace.join(requested)
    }))?;
    if !candidate.starts_with(&root) || candidate == root {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "outputs must be inside this workspace's artifacts/ directory",
        ));
    }
    let mut ancestor = candidate
        .parent()
        .ok_or_else(|| io::Error::other("output has no parent"))?;
    while !ancestor.exists() {
        ancestor = ancestor
            .parent()
            .ok_or_else(|| io::Error::other("output has no existing ancestor"))?;
    }
    let canonical = comparable(&ancestor.canonicalize()?);
    if !canonical.starts_with(&workspace)
        || (ancestor.starts_with(&root) && !canonical.starts_with(&root))
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "output directory resolves outside workspace artifacts",
        ));
    }
    Ok(candidate)
}

pub fn create_new(requested: &Path) -> io::Result<File> {
    let path = artifact_path(requested)?;
    fs::create_dir_all(
        path.parent()
            .ok_or_else(|| io::Error::other("output has no parent"))?,
    )?;
    OpenOptions::new().create_new(true).write(true).open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_reference_and_parent_traversal_outputs_without_writing() {
        assert!(artifact_path(Path::new("../outside.txt")).is_err());
        assert!(artifact_path(Path::new("artifacts/../Cargo.toml")).is_err());
        assert!(artifact_path(Path::new("D:/Desktop/sony-msx-hbf1xv-codex/new.log")).is_err());
        assert!(artifact_path(Path::new("artifacts/session/trace.tsv")).is_ok());
        let absolute = Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts/session/trace.tsv");
        assert!(artifact_path(&absolute).is_ok());
    }
}
