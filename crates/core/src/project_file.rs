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

use std::io::{Read, Write};
use std::path::Path;

use anyhow::{Context, Result};

use crate::und_folder::{draft_path, is_link};

/// The error of a file that is a link, or is not a plain file. Nothing
/// was written.
#[derive(Debug)]
pub struct LinkedFile(pub String);

impl std::fmt::Display for LinkedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is a link, or not a plain file, so und did not touch it. Replace it with a plain file and run the command again.",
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
            "{} is larger than {} MB, so und did not read it.",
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
        write!(f, "{} is not a text file, so und did not touch it.", self.0)
    }
}

impl std::error::Error for NotText {}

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
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => return Err(LinkedFile(name).into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("could not read {}", path.display()))
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    // A link is not followed, and a file that became a pipe must not make
    // the open wait.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) if is_link(path) => return Err(LinkedFile(name).into()),
        Err(error) => {
            return Err(error).with_context(|| format!("could not read {}", path.display()))
        }
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(LinkedFile(name).into());
    }
    if meta.len() > limit {
        return Err(TooLarge(name, limit).into());
    }
    // One byte more than the limit, in case the file grew since.
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("could not read {}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err(TooLarge(name, limit).into());
    }
    // Text only: a file that is not would be damaged by writing it back.
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| NotText(name).into())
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
    let draft = draft_path(path)?;
    let cleanup = |error: anyhow::Error| {
        let _ = std::fs::remove_file(&draft);
        error
    };
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&draft)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .with_context(|| format!("could not write {}", path.display()))
        .map_err(cleanup)?;
    std::fs::set_permissions(&draft, existing.permissions())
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
