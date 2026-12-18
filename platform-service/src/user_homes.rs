//! Per-account home directories.
//!
//! Every account owns `/user/<username>` with the standard user directories
//! from the OS layout. The platform service creates them when an account is
//! provisioned and heals missing homes at startup, so the writable home area
//! in the file explorer always has somewhere to point. Creation is
//! best-effort: an account whose home cannot be created stays usable (the
//! personal store is independent), and the home area simply reports absent
//! rather than exposing a wrong directory.

use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use rumahl_core::AccountStateRepository;
use rumahl_persistence_sqlite::SqliteAccountStateRepository;
use rumahl_platform_buildroot::{FilesystemLayout, USER_DIRECTORIES};

const HOME_MODE: u32 = 0o2770;
const SHARED_MODE: u32 = 0o1777;

/// The configured home root: `RUMAHL_HOME_ROOT` or the OS layout.
pub fn home_root() -> PathBuf {
    std::env::var_os("RUMAHL_HOME_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| FilesystemLayout::system().home_root().to_path_buf())
}

/// A directory name we are willing to create on the host. Account usernames
/// are already validated by the auth layer; this is defence in depth for the
/// one place a username becomes a host path.
fn usable_username(username: &str) -> bool {
    !username.is_empty()
        && username.len() <= 64
        && username != "."
        && username != ".."
        && !username.contains(['/', '\\', '\0'])
        && !username.chars().any(char::is_control)
}

/// Creates or completes one account's home directory. Idempotent: existing
/// directories keep their contents, missing standard directories are added.
pub fn ensure_user_home(home_root: &Path, username: &str) -> io::Result<PathBuf> {
    if !usable_username(username) {
        return Err(io::Error::other(
            "unusable account username for a home directory",
        ));
    }
    let home = home_root.join(username);
    create_directory(&home)?;
    let shared = ensure_shared_directory(home_root)?;
    migrate_legacy_desktop(&home)?;
    migrate_legacy_public(&home, &shared)?;
    for directory in USER_DIRECTORIES {
        if *directory == "Shared" {
            ensure_shared_link(&home, &shared)?;
        } else {
            create_directory(&home.join(directory))?;
        }
    }
    Ok(home)
}

/// The shared directory every account reaches through `<home>/Shared`.
fn ensure_shared_directory(home_root: &Path) -> io::Result<PathBuf> {
    let shared = home_root.join("shared");
    match std::fs::symlink_metadata(&shared) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            return Err(io::Error::other(
                "shared directory is not a plain directory",
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir(&shared)?;
            std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(SHARED_MODE))?;
        }
        Err(error) => return Err(error),
    }
    Ok(shared.canonicalize()?)
}

fn merge_directory(source: &Path, target: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let source_path = entry.path();
        let mut target_path = target.join(entry.file_name());
        if std::fs::symlink_metadata(&target_path).is_ok() {
            let source_meta = std::fs::symlink_metadata(&source_path)?;
            let target_meta = std::fs::symlink_metadata(&target_path)?;
            if source_meta.is_file()
                && target_meta.is_file()
                && std::fs::read(&source_path).ok() == std::fs::read(&target_path).ok()
            {
                std::fs::remove_file(&source_path)?;
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let (stem, extension) = match name.rfind('.') {
                Some(index) if index > 0 => (&name[..index], &name[index..]),
                _ => (name.as_str(), ""),
            };
            for copy in 2..10_000 {
                let candidate = target.join(format!("{stem} ({copy}){extension}"));
                if std::fs::symlink_metadata(&candidate).is_err() {
                    target_path = candidate;
                    break;
                }
            }
        }
        std::fs::rename(source_path, target_path)?;
    }
    if std::fs::read_dir(source)?.next().is_none() {
        std::fs::remove_dir(source)?;
    }
    Ok(())
}

/// Older releases kept a real `Public` directory; move its contents into the
/// shared directory and remove it now that `Shared` links to `/user/shared`.
fn migrate_legacy_public(home: &Path, shared: &Path) -> io::Result<()> {
    let legacy = home.join("Public");
    if let Ok(meta) = std::fs::symlink_metadata(&legacy)
        && meta.is_dir()
        && !meta.file_type().is_symlink()
    {
        merge_directory(&legacy, shared)?;
    }
    Ok(())
}

fn ensure_shared_link(home: &Path, shared: &Path) -> io::Result<()> {
    let link = home.join("Shared");
    match std::fs::symlink_metadata(&link) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if link.canonicalize().ok().as_deref() == Some(shared) {
                return Ok(());
            }
            std::fs::remove_file(&link)?;
        }
        Ok(meta) if meta.is_dir() => {
            merge_directory(&link, shared)?;
        }
        Ok(_) => return Err(io::Error::other("Shared path is not a directory link")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    symlink("../shared", link)
}

/// Older releases kept a lowercase `desktop`; move that real folder (or its
/// entries when `Desktop` already exists) to the canonical `Desktop`.
fn migrate_legacy_desktop(home: &Path) -> io::Result<()> {
    let legacy = home.join("desktop");
    let desktop = home.join("Desktop");
    let Ok(meta) = std::fs::symlink_metadata(&legacy) else {
        return Ok(());
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Ok(());
    }
    match std::fs::symlink_metadata(&desktop) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => std::fs::rename(&legacy, &desktop),
        Err(error) => Err(error),
        Ok(desktop_meta) if desktop_meta.is_dir() && !desktop_meta.file_type().is_symlink() => {
            merge_directory(&legacy, &desktop)
        }
        Ok(_) => Ok(()),
    }
}

fn apply_home_mode(path: &Path) -> io::Result<()> {
    match std::fs::set_permissions(path, std::fs::Permissions::from_mode(HOME_MODE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        Err(error) => Err(error),
    }
}

fn create_directory(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => Err(io::Error::other(
            "home directory path is not a plain directory",
        )),
        Ok(_) => apply_home_mode(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir_all(path)?;
            apply_home_mode(path)
        }
        Err(error) => Err(error),
    }
}

/// Ensures a home for every account of the deployment. Returns how many homes
/// existed or were created; individual failures are skipped, never fatal.
pub fn ensure_account_homes(
    accounts: &Path,
    home_root: &Path,
) -> Result<usize, crate::ServiceError> {
    let state = SqliteAccountStateRepository::open(accounts)?.load()?;
    let mut ensured = 0;
    for account in state.accounts().accounts() {
        match ensure_user_home(home_root, account.username().as_str()) {
            Ok(_) => ensured += 1,
            Err(error) => eprintln!(
                "rumahl platform: home for {} unavailable: {error}",
                account.username().as_str()
            ),
        }
    }
    Ok(ensured)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::LocalPasswordBlocklist;

    fn account(temp: &Path, username: &str) {
        crate::provision(
            &temp.join("accounts.sqlite"),
            username,
            "Test",
            rumahl_account_auth::SessionToken::generate()
                .unwrap()
                .encode()
                .to_string(),
            LocalPasswordBlocklist::default(),
        )
        .unwrap();
    }

    #[test]
    fn creates_the_home_with_the_standard_directories() {
        let temp = tempfile::tempdir().unwrap();
        let home = ensure_user_home(temp.path(), "alice").unwrap();

        assert_eq!(home, temp.path().join("alice"));
        for directory in USER_DIRECTORIES {
            assert!(home.join(directory).is_dir(), "missing {directory}");
        }
        assert_eq!(
            std::fs::metadata(&home).unwrap().permissions().mode() & 0o7777,
            HOME_MODE
        );
        // Idempotent: a second pass keeps existing content.
        std::fs::write(home.join("Documents/notes.txt"), b"keep").unwrap();
        ensure_user_home(temp.path(), "alice").unwrap();
        assert_eq!(
            std::fs::read(home.join("Documents/notes.txt")).unwrap(),
            b"keep"
        );
    }

    #[test]
    fn refuses_unusable_names_and_symlinked_homes() {
        let temp = tempfile::tempdir().unwrap();
        assert!(ensure_user_home(temp.path(), "../escape").is_err());
        assert!(ensure_user_home(temp.path(), "a/b").is_err());
        assert!(ensure_user_home(temp.path(), "").is_err());

        let outside = temp.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, temp.path().join("alice")).unwrap();
        assert!(ensure_user_home(temp.path(), "alice").is_err());
    }

    #[test]
    fn shares_the_shared_folder_and_migrates_public() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("alice");
        std::fs::create_dir_all(home.join("Public")).unwrap();
        std::fs::write(home.join("Public/plan.txt"), b"shared").unwrap();
        ensure_user_home(temp.path(), "alice").unwrap();
        let link = home.join("Shared");
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(!home.join("Public").exists());
        assert_eq!(
            std::fs::read(temp.path().join("shared/plan.txt")).unwrap(),
            b"shared"
        );
        assert!(link.join("plan.txt").is_file());
    }

    #[test]
    fn moves_legacy_desktop_files_to_the_capitalized_desktop() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("alice");
        std::fs::create_dir_all(home.join("desktop")).unwrap();
        std::fs::write(home.join("desktop/notes.txt"), b"desk").unwrap();
        ensure_user_home(temp.path(), "alice").unwrap();
        assert!(!home.join("desktop").exists());
        assert_eq!(
            std::fs::read(home.join("Desktop/notes.txt")).unwrap(),
            b"desk"
        );

        // Both folders present: entries are merged and the empty legacy folder removed.
        std::fs::create_dir_all(home.join("desktop")).unwrap();
        std::fs::write(home.join("desktop/keep.txt"), b"keep").unwrap();
        ensure_user_home(temp.path(), "alice").unwrap();
        assert!(!home.join("desktop").exists());
        assert_eq!(
            std::fs::read(home.join("Desktop/keep.txt")).unwrap(),
            b"keep"
        );
    }

    #[test]
    fn heals_every_existing_account() {
        let temp = tempfile::tempdir().unwrap();
        account(temp.path(), "alice");
        account(temp.path(), "bob");
        std::fs::create_dir_all(temp.path().join("home/alice")).unwrap();

        let ensured = ensure_account_homes(
            &temp.path().join("accounts.sqlite"),
            &temp.path().join("home"),
        )
        .unwrap();

        assert_eq!(ensured, 2);
        assert!(temp.path().join("home/alice/Documents").is_dir());
        assert!(temp.path().join("home/bob/Documents").is_dir());
    }
}
