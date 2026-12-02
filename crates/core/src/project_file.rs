//! A file in the project itself (not in `.und`) that und reads or writes
//! on the person's request: the agent note in `AGENTS.md` or `CLAUDE.md`,
//! and the files `und export` makes in the project folder.
//!
//! A project can come with a clone or an unpacked archive, and such a file
//! can be a link to a file somewhere else, like a shell start file in the
//! home folder. None of these functions follows a link: a link is refused
//! with `LinkedFile`, which names the file, and nothing is written. The
//! files in `.und` have the same rule in `und_folder`.
//!
//! A new file is made with `create_new`, which never follows a link. An
//! existing file is replaced by a draft next to it (also `create_new`,
//! under a random name) that is renamed into place, so a reader never
//! sees half of it and the rename only ever replaces the name, never what
//! a link points at. The replacement keeps the file's permissions.
//!
//! Only the file and its draft are never followed. The folder is not
//! checked, unlike a `.und` folder: the person may have reached the
//! project folder through a link on purpose.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};

use crate::und_folder::{draft_path, is_link, read_plain, remove_old_drafts, NotRead, ReadFailed};

/// The error of a file that is a link, or is not a plain file. Nothing
/// was written.
#[derive(Debug)]
pub struct LinkedFile(pub String);

impl std::fmt::Display for LinkedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is a link, or not an ordinary file, so und did not touch it. replace it with an ordinary file and run the command again",
            self.0
        )
    }
}

impl std::error::Error for LinkedFile {}

/// The error of a file that is too large to read.
#[derive(Debug)]
pub struct TooLarge(pub String, pub u64);

impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is larger than {} MB, so und did not read it",
            self.0,
            self.1 >> 20
        )
    }
}

impl std::error::Error for TooLarge {}

/// The error of a file that is not text.
#[derive(Debug)]
pub struct NotText(pub String);

impl std::fmt::Display for NotText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is not a text file, so und did not touch it", self.0)
    }
}

impl std::error::Error for NotText {}

/// The error of a file the person made read-only. It is not replaced.
#[derive(Debug)]
pub struct ReadOnly(pub String);

impl std::fmt::Display for ReadOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is read-only, so und did not change it. make it writable and run the command again",
            self.0
        )
    }
}

impl std::error::Error for ReadOnly {}

/// True when the person who runs und cannot write to the file: on Unix
/// the owner's write bit is off, elsewhere the read-only flag is on.
fn is_read_only(meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o200 == 0
    }
    #[cfg(not(unix))]
    {
        meta.permissions().readonly()
    }
}

/// The name of the file for a sentence.
fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    )
}

/// The text of the file at `path`, `None` when there is none. Never
/// follows a link: a link, or anything that is not a plain file (a
/// folder, a pipe), is refused, and so is a file larger than `limit`
/// bytes. It is checked before the file is opened, and again on the open
/// file, so a file swapped in between is not read.
pub fn read(path: &Path, limit: u64) -> Result<Option<String>> {
    let name = name_of(path);
    match read_plain(path, limit) {
        Ok(None) => Ok(None),
        // Text only: a file that is not would be damaged by writing it back.
        Ok(Some(bytes)) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| NotText(name).into()),
        Err(ReadFailed::Refused(NotRead::Link | NotRead::NotPlain)) => Err(LinkedFile(name).into()),
        Err(ReadFailed::Refused(NotRead::TooLarge)) => Err(TooLarge(name, limit).into()),
        Err(ReadFailed::Other(error)) => Err(error),
    }
}

/// Writes `text` as the whole content of the file at `path`. A link at
/// `path` is refused. A file that is not there is made, never through a
/// link. A file that is there is replaced by a draft that is renamed
/// into place, with the permissions the file had.
pub fn write(path: &Path, text: &str) -> Result<()> {
    let name = name_of(path);
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path);
    match made {
        Ok(mut file) => {
            // Made by this call: nothing was there to be a link.
            return file
                .write_all(text.as_bytes())
                .and_then(|()| file.sync_all())
                .with_context(|| format!("could not write {}", path.display()));
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => {
            if is_link(path) {
                return Err(LinkedFile(name).into());
            }
            return Err(error).with_context(|| format!("could not write {}", path.display()));
        }
    }
    // Something is there. Only a plain file is replaced.
    let existing = std::fs::symlink_metadata(path)
        .with_context(|| format!("could not write {}", path.display()))?;
    if !existing.file_type().is_file() {
        return Err(LinkedFile(name).into());
    }
    // A file the person made read-only stays as it is: a rename would
    // replace it whatever its permissions say.
    if is_read_only(&existing) {
        return Err(ReadOnly(name).into());
    }
    remove_old_drafts(path)?;
    let draft = draft_path(path)?;
    let cleanup = |error: anyhow::Error| {
        let _ = std::fs::remove_file(&draft);
        error
    };
    // The permissions are set on the open draft, not on its path, and the
    // draft is on disk before the rename.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&draft)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.set_permissions(existing.permissions())?;
            file.sync_all()
        })
        .with_context(|| format!("could not write {}", path.display()))
        .map_err(cleanup)?;
    // Checked again just before: a rename replaces a link at `path`
    // itself, never what it points at, but a link there is still refused.
    if is_link(path) {
        return Err(cleanup(LinkedFile(name).into()));
    }
    std::fs::rename(&draft, path)
        .with_context(|| format!("could not write {}", path.display()))
        .map_err(cleanup)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("und-project-file-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_missing_file_is_made_and_a_file_that_is_there_is_replaced() {
        let dir = folder("plain");
        let file = dir.join("NOTE.md");
        assert_eq!(read(&file, 1000).unwrap(), None);
        write(&file, "one\n").unwrap();
        assert_eq!(read(&file, 1000).unwrap().as_deref(), Some("one\n"));
        write(&file, "two\n").unwrap();
        assert_eq!(read(&file, 1000).unwrap().as_deref(), Some("two\n"));
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(left.len(), 1, "no draft is left behind");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_draft_left_a_day_ago_is_deleted_and_a_new_one_is_not() {
        let dir = folder("drafts");
        let file = dir.join("NOTE.md");
        std::fs::write(&file, "one\n").unwrap();
        let old = dir.join(".NOTE.md-0000000000000000.new");
        let young = dir.join(".NOTE.md-1111111111111111.new");
        // Old, but not in the form of a draft: the person's own files.
        let own = [
            ".NOTE.md-backup.new",
            ".NOTE.md-000000000000000.new",
            ".NOTE.md-00000000000000000.new",
            ".NOTE.md-ABCDEF0123456789.new",
            ".NOTE.md-0000000000000000.new.bak",
        ]
        .map(|name| dir.join(name));
        let two_days = std::time::Duration::from_secs(2 * 24 * 60 * 60);
        for path in own.iter().chain([&old, &young]) {
            std::fs::write(path, "x").unwrap();
        }
        for path in own.iter().chain([&old]) {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(std::time::SystemTime::now() - two_days)
                .unwrap();
        }
        write(&file, "two\n").unwrap();
        assert!(!old.exists());
        assert!(young.exists());
        for path in &own {
            assert!(path.exists(), "{} was deleted", path.display());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_project_folder_reached_through_a_link_is_fine() {
        let dir = folder("folder-link");
        let real = dir.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let through = dir.join("through");
        std::os::unix::fs::symlink(&real, &through).unwrap();
        write(&through.join("NOTE.md"), "one\n").unwrap();
        write(&through.join("NOTE.md"), "two\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(real.join("NOTE.md")).unwrap(),
            "two\n"
        );
        assert_eq!(
            read(&through.join("NOTE.md"), 1000).unwrap().as_deref(),
            Some("two\n")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_is_not_text_is_not_read() {
        let dir = folder("binary");
        let file = dir.join("NOTE.md");
        std::fs::write(&file, [0x66, 0xff, 0xfe]).unwrap();
        let error = read(&file, 1000).unwrap_err();
        assert!(error.downcast_ref::<NotText>().is_some(), "{error}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_larger_than_the_limit_is_not_read() {
        let dir = folder("limit");
        let file = dir.join("NOTE.md");
        std::fs::write(&file, "x".repeat(11)).unwrap();
        assert!(read(&file, 11).unwrap().is_some());
        let error = read(&file, 10).unwrap_err();
        assert!(error.downcast_ref::<TooLarge>().is_some(), "{error}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("mode");
        let file = dir.join("NOTE.md");
        std::fs::write(&file, "one\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        write(&file, "two\n").unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_file_is_not_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("read-only");
        let file = dir.join("NOTE.md");
        std::fs::write(&file, "mine\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
        let error = write(&file, "theirs\n").unwrap_err();
        assert_eq!(
            error.to_string(),
            "NOTE.md is read-only, so und did not change it. make it writable and run the command again"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no draft");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_neither_read_nor_written_and_what_it_points_at_stays() {
        use std::os::unix::fs::symlink;
        let dir = folder("link");
        let outside = dir.join("outside.txt");
        std::fs::write(&outside, "mine\n").unwrap();
        let link = dir.join("NOTE.md");
        symlink(&outside, &link).unwrap();
        for result in [read(&link, 1000).map(|_| ()), write(&link, "theirs\n")] {
            let error = result.unwrap_err();
            let said = error.to_string();
            assert!(said.starts_with("NOTE.md is a link"), "{said}");
        }
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine\n");

        // A link that points nowhere is refused too, and nothing is made
        // where it points.
        let nowhere = dir.join("nowhere.txt");
        let dangling = dir.join("OTHER.md");
        symlink(&nowhere, &dangling).unwrap();
        assert!(write(&dangling, "theirs\n").is_err());
        assert!(read(&dangling, 1000).is_err());
        assert!(!nowhere.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
