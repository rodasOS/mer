//! Files that hold terminal output may contain secrets, so they are private to the user:
//! on Unix, directories are `0700` and files `0600`, whatever the umask or home directory says.
//! On Windows, `%LOCALAPPDATA%` inherits the user's private NTFS DACL.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// Creates `dir` (and its parents) as private (`0700` on Unix) and tightens it if it already existed.
pub(crate) fn create_dir(dir: &Path) -> io::Result<()> {
    if dir.as_os_str().is_empty() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        // Best effort: a directory we do not own cannot be changed, and the files inside are
        // private on their own.
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// Makes sure `path` exists as an (empty if new) private file, so `SQLite` and the `-wal` and
/// `-shm` files it derives from it start private.
pub(crate) fn touch(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let file =
            OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(path)?;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
    }
    Ok(())
}

/// Writes `bytes` to `path` as a private file, replacing what was there.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(unix)]
    let mut file = {
        let file =
            OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        file
    };
    #[cfg(not(unix))]
    let mut file = OpenOptions::new().write(true).create(true).truncate(true).open(path)?;
    file.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        fs::metadata(path).expect("exists").permissions().mode() & 0o777
    }

    #[test]
    fn new_directories_and_files_are_private() {
        let root = tempfile::tempdir().expect("temp dir");
        let dir = root.path().join("a/b");
        create_dir(&dir).expect("creates");
        #[cfg(unix)]
        assert_eq!(mode(&dir), 0o700);

        let file = dir.join("x.bin");
        write(&file, b"secret").expect("writes");
        #[cfg(unix)]
        assert_eq!(mode(&file), 0o600);
        assert_eq!(fs::read(&file).expect("reads"), b"secret");
    }

    #[test]
    fn touch_keeps_existing_data() {
        let root = tempfile::tempdir().expect("temp dir");
        let dir = root.path().join("state");
        fs::create_dir(&dir).expect("creates");
        let file = dir.join("old.db");
        fs::write(&file, b"data").expect("writes");

        #[cfg(unix)]
        {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("loosens");
            fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("loosens");
        }

        create_dir(&dir).expect("tightens");
        touch(&file).expect("tightens");
        #[cfg(unix)]
        {
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&file), 0o600);
        }
        assert_eq!(fs::read(&file).expect("reads"), b"data", "touch must not erase the file");
    }

    #[test]
    fn an_empty_path_is_ignored() {
        create_dir(Path::new("")).expect("a relative file name has an empty parent");
    }
}
