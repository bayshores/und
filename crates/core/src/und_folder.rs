//! Every file und reads or writes in a project's `.und` folder goes
//! through here.
//!
//! A `.und` folder can come with a project someone cloned or unpacked.
//! So none of its parts is followed when it is a link: not the folder,
//! not a file in it, not the name a file is written under first. A link
//! is refused with `trust::LinkedMap`, and nothing is written. A file is
//! written under a new name of its own first (`create_new`, which never
//! follows a link) and then renamed into place inside the folder.
//!
//! The trail, pins and understood files also hold the id of the map
//! they were written for. They are used only when the map next to them
//! is the person's own (`Store::is_mine`) and has that id, so ones that
//! came without a map, or with someone else's, are never mixed into the
//! person's map.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::Connection;

use crate::store::{Store, DATA_DIR};
use crate::trust::LinkedMap;

/// The largest value read or written, in bytes: far above the facts of
/// any source file und reads.
const VALUE_LIMIT: i32 = 64 << 20;

pub(crate) fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// An error when `dir` is a `.und` folder that is a link or not a plain
/// folder, or its `.gitignore` is a link. A folder that is not there
/// yet is fine.
fn refuse_linked_folder(dir: &Path) -> Result<()> {
    if dir.file_name().is_some_and(|n| n == DATA_DIR) {
        if let Ok(meta) = std::fs::symlink_metadata(dir) {
            if !meta.is_dir() {
                return Err(LinkedMap.into());
            }
        }
        if is_link(&dir.join(".gitignore")) {
            return Err(LinkedMap.into());
        }
    }
    Ok(())
}

/// An error when the database, its `-wal`, `-shm` or `-lock` file, or (in a
/// `.und` folder) the folder or its `.gitignore` is a link, or when `.und` is
/// not a plain folder. Nothing is written before this is checked.
pub(crate) fn refuse_links(db_path: &Path) -> Result<()> {
    for suffix in ["", "-wal", "-shm", "-lock"] {
        let mut path = db_path.as_os_str().to_owned();
        path.push(suffix);
        if is_link(Path::new(&path)) {
            return Err(LinkedMap.into());
        }
    }
    match db_path.parent() {
        Some(dir) => refuse_linked_folder(dir),
        None => Ok(()),
    }
}

/// Makes the folder `dir` when it is missing. A `.und` folder gets a
/// `.gitignore` that keeps und's data out of the person's git history.
pub(crate) fn make_folder(dir: &Path) -> Result<()> {
    refuse_linked_folder(dir)?;
    std::fs::create_dir_all(dir)
        .with_context(|| format!("could not create the folder {}", dir.display()))?;
    refuse_linked_folder(dir)?;
    if dir.file_name().is_some_and(|n| n == DATA_DIR) {
        // `create_new` never follows a link, also not one that points
        // nowhere.
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(".gitignore"))
            .and_then(|mut file| file.write_all(b"*\n"));
    }
    Ok(())
}

/// The database file, opened without following a link, and whether this
/// open made it. A file that was there, also an empty one, may come from
/// someone else. On systems without a way to refuse a link while opening,
/// the check of `refuse_links` before it is what there is.
fn open_no_link(db_path: &Path) -> Result<(std::fs::File, bool)> {
    let failed = |error: std::io::Error| -> anyhow::Error {
        if refuse_links(db_path).is_err() {
            LinkedMap.into()
        } else {
            anyhow::Error::new(error)
                .context(format!("could not open the database {}", db_path.display()))
        }
    };
    // `create_new` never follows a link, also not one that points nowhere.
    let made = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(db_path);
    let (file, made_now) = match made {
        Ok(file) => (file, true),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let mut options = std::fs::OpenOptions::new();
            options.read(true).write(true);
            no_follow(&mut options);
            (options.open(db_path).map_err(failed)?, false)
        }
        Err(error) => return Err(failed(error)),
    };
    if !file.metadata()?.is_file() {
        return Err(LinkedMap.into());
    }
    Ok((file, made_now))
}

pub(crate) fn no_follow(options: &mut std::fs::OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    let _ = options;
}

/// True when `path`, not followed if it is a link, is the file `file`.
fn same_file(file: &std::fs::File, path: &Path) -> bool {
    let Ok(now) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if now.file_type().is_symlink() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        file.metadata()
            .is_ok_and(|held| held.dev() == now.dev() && held.ino() == now.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        true
    }
}

fn remove_if_there(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("could not delete {}", path.display())),
    }
}

/// How long each commit waits for the disk. In WAL mode neither choice can
/// break the file; outside it only `Full` is safe (`switch_to_wal`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DiskWait {
    /// The commit returns once it is on the disk (SQLite's `FULL`). For
    /// what a scan cannot make again.
    Full,
    /// The commit returns before it is on the disk (SQLite's `NORMAL`). A
    /// power cut or a crash of the computer (not of und) can undo the last
    /// commits since the last checkpoint. For what a scan makes again.
    Normal,
}

/// Switches `conn` to WAL mode and says whether it is in it now. SQLite
/// does not fail when it cannot switch (on some network or FUSE mounts,
/// for example): it keeps the mode it had. Outside WAL, a commit with
/// `DiskWait::Normal` can break the whole file on a power cut, so the
/// caller then uses `DiskWait::Full` for every commit.
pub(crate) fn switch_to_wal(conn: &Connection) -> Result<bool> {
    #[cfg(test)]
    let ask = if NO_WAL.get() {
        // As on a mount where SQLite cannot use WAL: it keeps another mode.
        "PRAGMA journal_mode = DELETE"
    } else {
        "PRAGMA journal_mode = WAL"
    };
    #[cfg(not(test))]
    let ask = "PRAGMA journal_mode = WAL";
    let mode: String = conn.query_row(ask, [], |row| row.get(0))?;
    Ok(mode.eq_ignore_ascii_case("wal"))
}

#[cfg(test)]
thread_local! {
    /// Tests: `switch_to_wal` on this thread finds WAL mode unavailable.
    pub(crate) static NO_WAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, the commits on its connection do not wait for the disk
/// (`DiskWait::Normal`). Dropped, also when a panic unwinds through it, it
/// sets `DiskWait::Full` again, so no later write runs without the wait.
pub(crate) struct NoDiskWait<'a> {
    conn: &'a mut Connection,
}

impl<'a> NoDiskWait<'a> {
    /// Starts it on `conn`. Not inside a transaction, and only in WAL mode.
    pub(crate) fn start(conn: &'a mut Connection) -> Result<NoDiskWait<'a>> {
        set_disk_wait(conn, DiskWait::Normal)?;
        Ok(NoDiskWait { conn })
    }

    pub(crate) fn conn(&mut self) -> &mut Connection {
        self.conn
    }

    /// Ends it, with the error of setting `DiskWait::Full` again.
    pub(crate) fn end(self) -> Result<()> {
        let result = set_disk_wait(self.conn, DiskWait::Full);
        // Set already: dropping it would only do it a second time.
        std::mem::forget(self);
        result
    }
}

impl Drop for NoDiskWait<'_> {
    fn drop(&mut self) {
        // Nothing to report from a drop; a connection that cannot even
        // take a pragma fails its next write as well.
        let _ = set_disk_wait(self.conn, DiskWait::Full);
    }
}

/// Sets how long each next commit on `conn` waits for the disk. Not inside
/// a transaction.
pub(crate) fn set_disk_wait(conn: &Connection, wait: DiskWait) -> Result<()> {
    let level = match wait {
        DiskWait::Full => "FULL",
        DiskWait::Normal => "NORMAL",
    };
    conn.pragma_update(None, "synchronous", level)?;
    Ok(())
}

/// How long the commits on `conn` wait for the disk now.
#[cfg(test)]
pub(crate) fn disk_wait(conn: &Connection) -> Result<DiskWait> {
    // SQLite gives 1 for NORMAL and 2 for FULL.
    let level: i64 = conn.query_row("PRAGMA synchronous", [], |row| row.get(0))?;
    Ok(if level >= 2 {
        DiskWait::Full
    } else {
        DiskWait::Normal
    })
}

/// Exclusive advisory lock held across initial database open, stale
/// `-wal`/`-shm` cleanup, WAL transition, and schema/seal setup.
///
/// The lock file (`<db_path>-lock`) is intentionally left on disk when
/// dropped so concurrent waiters always lock the same inode.
pub(crate) struct OpenLock {
    _file: std::fs::File,
}

fn lock_database_open(db_path: &Path) -> Result<OpenLock> {
    refuse_links(db_path)?;
    let mut lock_os = db_path.as_os_str().to_owned();
    lock_os.push("-lock");
    let lock_path = std::path::PathBuf::from(lock_os);
    let (file, _) = open_no_link(&lock_path)?;
    if !same_file(&file, &lock_path) {
        return Err(LinkedMap.into());
    }
    match file.lock() {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::Unsupported => {}
        Err(error) => {
            return Err(anyhow::Error::new(error)
                .context(format!("could not lock the database {}", db_path.display())));
        }
    }
    Ok(OpenLock { _file: file })
}

/// Opens (or makes) the SQLite database at `db_path`, whose folder is
/// there already, and says whether this open made the file. No part of
/// it is followed when it is a link, and the file is opened as one that
/// may come from someone else.
///
/// Returns an [`OpenLock`] that the caller must keep alive until WAL mode,
/// schema setup, and ownership sealing have finished, so another opener
/// cannot remove `-wal`/`-shm` out from under an initializing database.
pub(crate) fn open_database(db_path: &Path) -> Result<(Connection, bool, OpenLock)> {
    let lock = lock_database_open(db_path)?;
    // The database file is opened, or made, without following a link,
    // and SQLite must then open that same file. (SQLite's own
    // `SQLITE_OPEN_NOFOLLOW` refuses a link anywhere in the path, such
    // as macOS's `/var`, so it cannot be used.)
    let (file, made_now) = open_no_link(db_path)?;
    // A `-wal` file next to a database with nothing in it is not this
    // database's: SQLite would read the pages in it as the database.
    // (A database und uses holds its first page in the file itself.)
    if made_now || file.metadata()?.len() == 0 {
        for suffix in ["-wal", "-shm"] {
            let mut path = db_path.as_os_str().to_owned();
            path.push(suffix);
            // `refuse_links` checked these are not links.
            remove_if_there(Path::new(&path))?;
        }
    }
    let conn = Connection::open(db_path)
        .with_context(|| format!("could not open the database {}", db_path.display()))?;
    if !same_file(&file, db_path) {
        return Err(LinkedMap.into());
    }
    drop(file);
    // The file may come from someone else: no writing to the schema by
    // hand, no functions called from it, no triggers or views (und makes
    // none), and no value larger than und ever writes.
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)?;
    conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, VALUE_LIMIT)?;
    Ok((conn, made_now, lock))
}

/// Why `read_plain` did not read a file.
pub(crate) enum NotRead {
    /// The file is a link.
    Link,
    /// It is not a plain file (a folder, a named pipe).
    NotPlain,
    /// It is larger than the limit.
    TooLarge,
}

/// How `read_plain` failed: a file it refuses, or an error of the system.
pub(crate) enum ReadFailed {
    Refused(NotRead),
    Other(anyhow::Error),
}

/// The bytes of the plain file at `path`, `None` when there is none. The
/// one place that opens a file that may be a link someone else made: a
/// link is not followed, anything but a plain file (a named pipe would
/// never end) and a file larger than `limit` are refused, and the file is
/// checked before it is opened and again on the open file. The folder of
/// `path` is not checked here.
pub(crate) fn read_plain(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, ReadFailed> {
    let other = |error: std::io::Error| {
        ReadFailed::Other(
            anyhow::Error::new(error).context(format!("could not read {}", path.display())),
        )
    };
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(other(error)),
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(ReadFailed::Refused(NotRead::Link))
        }
        Ok(meta) if !meta.is_file() => return Err(ReadFailed::Refused(NotRead::NotPlain)),
        Ok(_) => {}
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    no_follow(&mut options);
    // A plain file swapped for a named pipe after the check above does
    // not make the open wait.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) if is_link(path) => return Err(ReadFailed::Refused(NotRead::Link)),
        Err(error) => return Err(other(error)),
    };
    let meta = file.metadata().map_err(other)?;
    if !meta.is_file() {
        return Err(ReadFailed::Refused(NotRead::NotPlain));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(other)?;
    if bytes.len() as u64 > limit {
        return Err(ReadFailed::Refused(NotRead::TooLarge));
    }
    Ok(Some(bytes))
}

/// The largest file `read_text` reads, in bytes: far above any pins or
/// marks und writes.
pub(crate) const READ_LIMIT: u64 = 8 << 20;

/// The text of the file at `path` in a `.und` folder, `None` when there
/// is none. A link is refused, and so is anything but a plain file or a
/// file larger than `READ_LIMIT` (see `read_plain`).
pub(crate) fn read_text(path: &Path) -> Result<Option<String>> {
    if let Some(dir) = path.parent() {
        refuse_linked_folder(dir)?;
    }
    match read_plain(path, READ_LIMIT) {
        Ok(None) => Ok(None),
        Ok(Some(bytes)) => String::from_utf8(bytes)
            .map(Some)
            .with_context(|| format!("could not read {}", path.display())),
        Err(ReadFailed::Refused(NotRead::Link)) => Err(LinkedMap.into()),
        Err(ReadFailed::Refused(NotRead::NotPlain)) => Err(anyhow!(
            "{} is not an ordinary file, so und did not read it. delete it and try again",
            path.display()
        )),
        Err(ReadFailed::Refused(NotRead::TooLarge)) => bail!(
            "{} is over {} MiB, far more than und ever writes there, so und did not read it. delete it and try again",
            path.display(),
            READ_LIMIT >> 20
        ),
        Err(ReadFailed::Other(error)) => Err(error),
    }
}

/// How old a draft left by `write_text` must be before a later write of
/// the same file deletes it: one that is younger may still be written.
const OLD_DRAFT: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// The start of the name of every draft of the file at `path`:
/// `.<name>-`.
fn draft_prefix(path: &Path) -> Result<String> {
    let file_name = path
        .file_name()
        .context("a file with no name")?
        .to_string_lossy();
    Ok(format!(".{file_name}-"))
}

/// How many random bytes make the name of a draft, and so how many
/// lowercase hex characters stand between `.<name>-` and `.new`.
const DRAFT_BYTES: usize = 8;

/// True when `name` is exactly the form of a draft name `draft_path`
/// makes: the prefix, `DRAFT_BYTES * 2` lowercase hex characters, `.new`.
/// A file of the person's own, like `.CLAUDE.md-backup.new`, is not one.
fn is_draft_name(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(".new"))
        .is_some_and(|hex| {
            hex.len() == DRAFT_BYTES * 2
                && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

/// Deletes the drafts of the file at `path` that are older than a day,
/// left by a program that ended between writing and renaming. Only plain
/// files named like a draft of this file are touched.
pub(crate) fn remove_old_drafts(path: &Path) -> Result<()> {
    let dir = path.parent().context("a file in no folder")?;
    let draft_start = draft_prefix(path)?;
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        // `DirEntry::metadata` does not follow a link: only plain files.
        let old = entry.metadata().is_ok_and(|meta| {
            meta.is_file()
                && meta
                    .modified()
                    .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > OLD_DRAFT))
        });
        if old && is_draft_name(&name, &draft_start) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}

/// A name for a draft of the file at `path`, in the same folder, that no
/// other file has: a random one.
pub(crate) fn draft_path(path: &Path) -> Result<std::path::PathBuf> {
    let dir = path.parent().context("a file in no folder")?;
    let mut name = [0u8; DRAFT_BYTES];
    getrandom::fill(&mut name).expect("the system gives random bytes");
    let hex: String = name.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(dir.join(format!("{}{hex}.new", draft_prefix(path)?)))
}

/// Writes `text` to the file at `path` in a `.und` folder, made when
/// missing: under a new name of its own first, then renamed into place,
/// so a reader never sees half of it. A link at `path` or in the folder
/// is refused, and nothing is written. Drafts of the same file older than
/// a day (left by a program that ended between the two steps) are
/// deleted.
pub(crate) fn write_text(path: &Path, text: &str) -> Result<()> {
    write_bytes(path, text.as_bytes())
}

/// `write_text` for bytes.
pub(crate) fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("a file in no folder")?;
    make_folder(dir)?;
    if is_link(path) {
        return Err(LinkedMap.into());
    }
    remove_old_drafts(path)?;
    let draft = draft_path(path)?;
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&draft)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            // On disk before the rename, so a crash leaves the old file
            // or the whole new one.
            file.sync_all()
        });
    if let Err(error) = written {
        let _ = std::fs::remove_file(&draft);
        return Err(error).with_context(|| format!("could not write {}", path.display()));
    }
    // Checked again just before: a rename replaces a link at `path`
    // itself, never what it points at, but a link there is refused.
    if is_link(path) {
        let _ = std::fs::remove_file(&draft);
        return Err(LinkedMap.into());
    }
    std::fs::rename(&draft, path).map_err(|error| {
        let _ = std::fs::remove_file(&draft);
        anyhow::Error::new(error).context(format!("could not write {}", path.display()))
    })
}

/// Deletes the file at `path` in a `.und` folder. A link is deleted
/// itself, never what it points at.
pub(crate) fn remove(path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        refuse_linked_folder(dir)?;
    }
    remove_if_there(path)
}

/// The id of the map of the project in `root` when it is the person's
/// own; `None` when the project has no map, its `.und` folder or map is
/// read-only (kept in und's cache instead), or someone else made it. A
/// map that is there is opened (as a scan would), a missing one is not
/// made.
pub fn map_if_mine(root: &Path) -> Result<Option<String>> {
    map_if_mine_at(&Store::default_path(root))
}

/// Like `map_if_mine`, for a map at `db` instead of `<root>/.und/graph.db`.
pub fn map_if_mine_at(db: &Path) -> Result<Option<String>> {
    if std::fs::symlink_metadata(db).is_err() {
        return Ok(None);
    }
    let store = match Store::open(db) {
        Ok(store) => store,
        Err(err) if crate::trust::is_read_only(&err) => return Ok(None),
        Err(err) => return Err(err),
    };
    if !store.is_mine() {
        return Ok(None);
    }
    store.meta("map_id")
}

/// Like `map_if_mine`, for a write: an error when there is no map of the
/// person's own to keep it with.
pub(crate) fn own_map(root: &Path) -> Result<String> {
    if project_is_read_only(root)? {
        return Err(crate::trust::ReadOnlyMap::at(&Store::default_path(root)).into());
    }
    own_map_at(&Store::default_path(root))
}

/// Like `own_map`, for a map at `db` instead of `<root>/.und/graph.db`.
pub(crate) fn own_map_at(db: &Path) -> Result<String> {
    if std::fs::symlink_metadata(db).is_err() {
        bail!("this project has no map yet. run `und scan` first");
    }
    if let Some(id) = map_if_mine_at(db)? {
        return Ok(id);
    }
    Err(Store::open(db)?.refusal())
}

/// Base cache folder for und's private cached maps: `UND_CACHE_DIR` when
/// set to an absolute path, else the user's cache folder once a program
/// called `trust::use_person_settings`, else `None` so library tests do
/// not write outside what the caller names.
fn cache_base() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(crate::work_lock::CACHE_DIR_ENV) {
        let dir = PathBuf::from(dir);
        return dir.is_absolute().then_some(dir);
    }
    if !crate::trust::using_person_settings() {
        return None;
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library").join("Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home().map(|home| home.join(".cache")))
    }
    .filter(|dir| dir.is_absolute())
}

fn refuse_linked_dir(dir: &Path) -> Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(dir) {
        if !meta.is_dir() {
            return Err(LinkedMap.into());
        }
    }
    Ok(())
}

/// `<cache>/und/<name>`, created with `0o700` permissions on Unix when
/// `create` is true. Refuses symlinks at `und` or `<name>`.
pub(crate) fn cache_subdir(name: &str, create: bool) -> Result<Option<PathBuf>> {
    let Some(base) = cache_base() else {
        return Ok(None);
    };
    let und_dir = base.join("und");
    let sub_dir = und_dir.join(name);
    refuse_linked_dir(&und_dir)?;
    refuse_linked_dir(&sub_dir)?;
    if create {
        std::fs::create_dir_all(&sub_dir)
            .with_context(|| format!("could not create the folder {}", sub_dir.display()))?;
        refuse_linked_dir(&und_dir)?;
        refuse_linked_dir(&sub_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&sub_dir, std::fs::Permissions::from_mode(0o700))
                .with_context(|| format!("could not secure the folder {}", sub_dir.display()))?;
        }
    }
    Ok(Some(sub_dir))
}

/// `<cache>/und/maps`, created with `0o700` permissions on Unix when
/// `create` is true. Refuses symlinks at `und` or `maps`.
fn cache_maps_root(create: bool) -> Result<Option<PathBuf>> {
    cache_subdir("maps", create)
}

/// `<cache>/und/mcp-sessions`, created with `0o700` permissions on Unix when
/// `create` is true. Refuses symlinks at `und` or `mcp-sessions`.
pub(crate) fn cache_mcp_sessions_root(create: bool) -> Result<Option<PathBuf>> {
    cache_subdir("mcp-sessions", create)
}

/// `<cache>/und/maps/<32-hex-hash>/graph.db` for the project in `root`.
/// When `create_dir` is true, creates the private directory (`0o700` on
/// Unix). Refuses symlinks along `und/maps/<hash>`.
pub(crate) fn cache_map_path(root: &Path, create_dir: bool) -> Result<Option<PathBuf>> {
    let Some(maps_dir) = cache_maps_root(create_dir)? else {
        return Ok(None);
    };
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let hash = blake3::hash(canonical.as_os_str().as_encoded_bytes());
    let project_dir = maps_dir.join(&hash.to_hex()[..32]);
    refuse_linked_dir(&project_dir)?;
    if create_dir {
        std::fs::create_dir_all(&project_dir)
            .with_context(|| format!("could not create the folder {}", project_dir.display()))?;
        refuse_linked_dir(&project_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&project_dir, std::fs::Permissions::from_mode(0o700))
                .with_context(|| {
                    format!("could not secure the folder {}", project_dir.display())
                })?;
        }
    }
    Ok(Some(project_dir.join("graph.db")))
}

/// Where und keeps the cached map of `root` when its `.und` folder cannot
/// be written (`<cache>/und/maps/<hash>/graph.db`), without creating any
/// folder. `None` when no cache folder is configured for this process.
pub fn cache_map_path_for(root: &Path) -> Result<Option<PathBuf>> {
    cache_map_path(root, false)
}

/// True when `db_path` lies inside und's private maps cache folder
/// (`<cache>/und/maps/<32-hex>/graph.db`).
pub(crate) fn is_cache_map_path(db_path: &Path) -> bool {
    if db_path.file_name().and_then(|n| n.to_str()) != Some("graph.db") {
        return false;
    }
    let Some(project_dir) = db_path.parent() else {
        return false;
    };
    let Some(hash_name) = project_dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if hash_name.len() != 32
        || !hash_name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return false;
    }
    let Some(maps_parent) = project_dir.parent() else {
        return false;
    };
    let Ok(Some(maps_root)) = cache_maps_root(false) else {
        return false;
    };
    if maps_parent == maps_root {
        return true;
    }
    match (maps_parent.canonicalize(), maps_root.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// True when `dir` cannot be written by this user, without touching the
/// filesystem.
fn dir_is_read_only(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let Ok(c_path) = CString::new(dir.as_os_str().as_bytes()) else {
            return false;
        };
        if unsafe { libc::access(c_path.as_ptr(), libc::W_OK) } != 0 {
            let err = std::io::Error::last_os_error();
            return err.kind() == std::io::ErrorKind::PermissionDenied
                || err.raw_os_error() == Some(libc::EROFS);
        }
        false
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(dir).is_ok_and(|meta| meta.permissions().readonly())
    }
}

/// True when the project's `.und` folder (or its map file) cannot be
/// written, so und keeps its map in the private cache folder instead and
/// turns off pins and the agent trail. Never writes into the project, and
/// still refuses symlinks with `trust::LinkedMap`.
pub fn project_is_read_only(root: &Path) -> Result<bool> {
    let db = Store::default_path(root);
    refuse_links(&db)?;
    let data = root.join(DATA_DIR);
    if std::fs::symlink_metadata(&db).is_ok() {
        return match Store::open(&db) {
            Ok(_) => Ok(false),
            Err(err) if crate::trust::is_read_only(&err) => Ok(true),
            // A broken map was opened read-write before SQLite rejected its
            // contents, so the `.und` folder itself is writable.
            Err(err) if crate::trust::is_broken_map(&err) => Ok(false),
            Err(err) => Err(err),
        };
    }
    if std::fs::symlink_metadata(&data).is_ok() {
        return Ok(dir_is_read_only(&data));
    }
    Ok(dir_is_read_only(root))
}
