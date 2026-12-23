use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Component, Path};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};

/// Prepare a directory within a Pecker-owned tree, without changing its ancestors.
/// When `create` is false, a missing directory is reported without creating it.
pub fn prepare_directory(root: &Path, directory: &Path, create: bool) -> io::Result<bool> {
    let descendants = directory
        .strip_prefix(root)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "outside private state root"))?;
    if !descendants
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid private state directory",
        ));
    }
    if !protect_directory(root)? {
        if !create {
            return Ok(false);
        }
        if let Some(parent) = root
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        create_directory(root)?;
    }
    let mut path = root.to_owned();
    for part in descendants.components() {
        path.push(part.as_os_str());
        if !protect_directory(&path)? {
            if !create {
                return Ok(false);
            }
            create_directory(&path)?;
        }
    }
    Ok(true)
}

fn protect_directory(path: &Path) -> io::Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if !metadata.is_dir() {
        return Err(invalid_entry(path));
    }
    #[cfg(unix)]
    if metadata.mode() & 0o7777 != 0o700 {
        let directory = File::open(path)?;
        verify_identity(path, &metadata, &directory.metadata()?)?;
        directory.set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    Ok(true)
}

fn create_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    let result = fs::DirBuilder::new().mode(0o700).create(path);
    #[cfg(not(unix))]
    let result = fs::create_dir(path);
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && protect_directory(path)? => {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn private_file_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    options.mode(0o600);
    options
}

/// Open the existing lock inode (or create it privately) so all writers lock the same file.
pub fn open_lock(path: &Path) -> io::Result<File> {
    let mut options = private_file_options();
    options.read(true);
    match options.create_new(true).open(path) {
        Ok(file) => return Ok(file),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let before = fs::symlink_metadata(path)?;
    if !before.is_file() {
        return Err(invalid_entry(path));
    }
    #[cfg(unix)]
    if before.nlink() != 1 {
        return Err(invalid_entry(path));
    }
    let file = options.create_new(false).open(path)?;
    #[cfg(unix)]
    {
        let after = file.metadata()?;
        verify_identity(path, &before, &after)?;
        if after.nlink() != 1 {
            return Err(invalid_entry(path));
        }
        if after.mode() & 0o7777 != 0o600 {
            // Pecker's lock files contain no data.
            if after.len() != 0 {
                return Err(invalid_entry(path));
            }
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(file)
}

#[cfg(unix)]
fn verify_identity(path: &Path, before: &fs::Metadata, after: &fs::Metadata) -> io::Result<()> {
    // Tighten the opened inode, not a replacement at the path we inspected.
    if (before.dev(), before.ino()) != (after.dev(), after.ino()) {
        return Err(invalid_entry(path));
    }
    Ok(())
}

fn invalid_entry(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("unexpected private state entry: {}", path.display()),
    )
}
