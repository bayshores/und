//! Keeps a program und started from outliving und.
//!
//! Every program `agents` starts (an agent, or an agent's `--version`)
//! goes through `spawn`, which ties it to und, and lists it until its
//! run ends, so `stop_all` can stop it. When the tie cannot be made, the
//! program does not run: an agent that outlives und keeps spending the
//! person's tokens with no one to stop it.
//!
//! What holds when und itself ends without stopping the program first
//! (it is killed, it crashes, or it exits from a signal handler):
//!
//! - Windows: the program is started suspended, put into a Job object
//!   that kills everything in it when its last handle closes, and only
//!   then let run, so everything it starts is in the Job too. und holds
//!   the only handles, and the system closes them when und ends in any
//!   way.
//! - Linux: the program gets the parent-death signal (SIGKILL), set
//!   between `fork` and `exec`; when und was already gone by then, the
//!   program does not start. The signal follows the thread that started
//!   the program, which in und waits for it until the run ends. It reaches
//!   only the program itself, so the watchdog below is used as well.
//! - Linux and macOS: a small watchdog (`/bin/sh`) starts first and leads
//!   a new process group, and the program is started inside that group.
//!   The watchdog reads a pipe that only und holds open. When und ends in
//!   any way the pipe closes, and the watchdog kills its group: the
//!   program and everything it started that did not leave the group on
//!   purpose. There is no moment with a program and no watchdog.
//!
//! At the end of each run the program's Job or group is ended too, so
//! nothing it left behind outlives the run.
//!
//! The limits, on Linux and macOS: a program that moves itself into a
//! new process group or session (a daemon, `setsid`) is not reached. A
//! kill of the watchdog itself (`kill -9` on it, or on every process of
//! the user) leaves the program running when und ends later. Task folders
//! are told apart by process id, so two und in different process id
//! namespaces (containers) that share one cache folder may remove each
//! other's folders. On Windows, a program that breaks away from the Job
//! is refused, since the Job does not allow it.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Held while a program and its watchdog start (`spawn`).
static SPAWNING: Mutex<()> = Mutex::new(());

/// Set by `stop_all`: no program starts after it.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// The programs running now, with their task folders.
static RUNNING: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

struct Entry {
    id: u64,
    tie: Arc<Tie>,
    folder: PathBuf,
    /// The run is ending: its `Guard` is ending the program and removing
    /// the folder.
    done: bool,
}

fn running() -> MutexGuard<'static, Vec<Entry>> {
    RUNNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Removes `folder`, trying again for up to `patience`: on Windows a
/// folder cannot go while a program that is ending still runs in it.
fn remove_folder(folder: &Path, patience: Duration) {
    let deadline = Instant::now() + patience;
    loop {
        match std::fs::remove_dir_all(folder) {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) if Instant::now() >= deadline => return,
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// How many programs und started in this process are running now. The
/// desktop app does not update itself while this is more than 0.
pub fn running_count() -> usize {
    running().iter().filter(|entry| !entry.done).count()
}

/// Whether `stop_all` was called in this process.
pub(super) fn stopped() -> bool {
    STOPPED.load(Ordering::SeqCst)
}

/// Stops every program und started in this process and is still
/// running, with everything those programs started, and removes their
/// task folders. No program starts after it in this process: a run that
/// is going ends as stopped (`RunError::Cancelled`), and a new one ends
/// so at once. For the end of und: a second Ctrl-C, or the app quitting.
/// It does not wait for the runs to return; it waits up to five seconds
/// for the task folders to go (on Windows, the programs must end first).
pub fn stop_all() {
    // Taken under the lock, ended outside it. A `Tie` that is held here
    // stays valid (its group id or Job handle) even if its run ends now.
    let (to_end, folders): (Vec<Arc<Tie>>, Vec<PathBuf>) = {
        let running = running();
        STOPPED.store(true, Ordering::SeqCst);
        let to_end = running
            .iter()
            .filter(|entry| !entry.done)
            .map(|entry| entry.tie.clone())
            .collect();
        let folders = running.iter().map(|entry| entry.folder.clone()).collect();
        (to_end, folders)
    };
    for tie in &to_end {
        tie.end_all();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    for folder in &folders {
        remove_folder(folder, deadline.saturating_duration_since(Instant::now()));
    }
}

/// What reaches a program and everything it started: its watchdog's
/// process group (Unix) or its Job (Windows). Ended when the last holder
/// drops it, which keeps the group id from being reused while it is held.
struct Tie {
    /// The watchdog, whose process id is the group's id.
    #[cfg(unix)]
    watchdog: Child,
    #[cfg(windows)]
    job: Job,
}

impl Tie {
    fn new() -> std::io::Result<Tie> {
        Ok(Tie {
            #[cfg(unix)]
            watchdog: watchdog()?,
            #[cfg(windows)]
            job: Job::new()?,
        })
    }

    /// Kills everything in the group or the Job.
    fn end_all(&self) {
        #[cfg(unix)]
        if let Ok(group) = i32::try_from(self.watchdog.id()) {
            // SAFETY: `kill` only sends a signal; a negative id names the
            // watchdog's process group. The watchdog is not yet reaped
            // (only `Drop` does that), so the id is still this group's.
            unsafe {
                libc::kill(-group, libc::SIGKILL);
            }
        }
        #[cfg(windows)]
        self.job.terminate();
    }
}

impl Drop for Tie {
    fn drop(&mut self) {
        // The watchdog goes with its group; its pipe closes after that.
        // The Job's handle closes with `job`, which kills what is left.
        self.end_all();
        #[cfg(unix)]
        let _ = self.watchdog.wait();
    }
}

/// A started program, tied to und. Ends the program when dropped, if it
/// still runs (a run that ended early, with a panic say), then everything
/// it left behind, then removes the task folder.
pub(super) struct Guard {
    id: u64,
    pub(super) child: Child,
    tie: Arc<Tie>,
    folder: PathBuf,
}

/// Starts `command` (already given its folder by `isolate`) for a run
/// whose task folder is `folder`.
pub(super) fn spawn(command: &mut Command, folder: &Path) -> std::io::Result<Guard> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if stopped() {
        return Err(stopping());
    }
    // One start at a time. On macOS (and other systems without `pipe2`)
    // the standard library makes a pipe and marks it close-on-exec in two
    // steps; a program started from another thread in between keeps that
    // pipe open. Two agents started at once could then each hold the
    // other's standard input open, and an agent that reads its task to the
    // end would wait until the other agent ends. Starts of programs that
    // are not agents (elsewhere in und) are short and only delay it.
    let _one_at_a_time = SPAWNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let tie = Tie::new().map_err(|error| {
        std::io::Error::other(format!(
            "und could not make sure it would stop with und ({error})"
        ))
    })?;
    #[cfg(target_os = "linux")]
    die_with_parent(command);
    #[cfg(unix)]
    let child = {
        use std::os::unix::process::CommandExt;
        command.process_group(tie.watchdog.id() as i32);
        command.spawn()?
    };
    #[cfg(windows)]
    let child = {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_SUSPENDED;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        let mut child = command.spawn()?;
        let tied = if tie.job.assign(&child) {
            resume(child.id())
        } else {
            Err(std::io::Error::other(
                "und could not make sure it would stop with und (the system refused a Job object)",
            ))
        };
        if let Err(error) = tied {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        child
    };
    let mut guard = Guard {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        child,
        tie: Arc::new(tie),
        folder: folder.to_path_buf(),
    };
    let mut list = running();
    // `stop_all` ran while the program started: it ends at once.
    if stopped() {
        drop(list);
        guard.kill();
        return Err(stopping());
    }
    list.push(Entry {
        id: guard.id,
        tie: guard.tie.clone(),
        folder: guard.folder.clone(),
        done: false,
    });
    Ok(guard)
}

fn stopping() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "und is stopping")
}

impl Guard {
    /// Kills the running program and everything it started, and reaps
    /// it.
    pub(super) fn kill(&mut self) {
        self.tie.end_all();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Kills what the program left behind after it ended.
    pub(super) fn kill_leftovers(&self) {
        self.tie.end_all();
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Marked first, so `stop_all` leaves the program alone from here
        // on; taken off the list only once the task folder is gone, so an
        // exit in between still removes it.
        if let Some(entry) = running().iter_mut().find(|entry| entry.id == self.id) {
            entry.done = true;
        }
        // A run that ended before it waited for the program (a panic):
        // the program still runs.
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
        }
        // Whatever is left in the group or the Job, the program included.
        self.tie.end_all();
        let _ = self.child.wait();
        remove_folder(&self.folder, Duration::from_secs(2));
        running().retain(|entry| entry.id != self.id);
    }
}

/// Whether a process with this id runs (or ran and is not yet reaped).
/// For task folders left behind: a folder whose process is gone is
/// removed.
pub(super) fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = i32::try_from(pid) else {
            return false;
        };
        // SAFETY: signal 0 sends nothing; it only checks the id.
        let sent = unsafe { libc::kill(pid, 0) };
        sent == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            CloseHandle, GetLastError, ERROR_ACCESS_DENIED, STILL_ACTIVE,
        };
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: plain calls with a handle that is closed before return.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return GetLastError() == ERROR_ACCESS_DENIED;
            }
            let mut code = 0u32;
            let read = GetExitCodeProcess(process, &mut code);
            CloseHandle(process);
            read == 0 || code == STILL_ACTIVE as u32
        }
    }
}

/// Linux: the program gets SIGKILL when the thread that started it ends,
/// which in und is when und ends. When und is already gone by the time
/// the program would start, it does not start.
#[cfg(target_os = "linux")]
fn die_with_parent(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: the closure runs between `fork` and `exec` and only makes
    // system calls that are safe there (`prctl`, `getppid`).
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            // und ended before the signal was set: it will never come.
            if libc::getppid() != parent {
                // No allocation here: this runs after `fork` in a process
                // with many threads.
                return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

/// Unix: starts the watchdog, the leader of a new process group that
/// the program then joins. It waits for its standard input to close,
/// which happens when und ends (the pipe's other end is und's alone, and
/// is not passed to any program), and then kills its whole group: the
/// program, everything the program started, and itself. Its own group
/// keeps a Ctrl-C in the terminal from reaching it; it needs nothing from
/// the environment.
#[cfg(unix)]
fn watchdog() -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    Command::new("/bin/sh")
        .args([
            "-c",
            "trap '' HUP INT TERM; while read -r line; do :; done; kill -9 0",
        ])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .current_dir("/")
        .process_group(0)
        .spawn()
}

/// A Job object that kills every process in it when its handle closes.
#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: a Job handle may be used from any thread; it is closed only in
// `Drop`, when no thread holds the `Job` any more.
#[cfg(windows)]
unsafe impl Send for Job {}
#[cfg(windows)]
unsafe impl Sync for Job {}

#[cfg(windows)]
impl Job {
    fn new() -> std::io::Result<Job> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        // SAFETY: plain calls; the handle is closed on failure, and else
        // by `Drop`. It is not inheritable, so no program holds it open.
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if set == 0 {
                let error = std::io::Error::last_os_error();
                CloseHandle(handle);
                return Err(error);
            }
            Ok(Job(handle))
        }
    }

    /// Puts the (still suspended) program into the Job.
    fn assign(&self, child: &Child) -> bool {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: both handles are open for the length of the call.
        unsafe {
            windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(
                self.0,
                child.as_raw_handle() as _,
            ) != 0
        }
    }

    fn terminate(&self) {
        // SAFETY: the handle is open while `self` lives.
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0, 1);
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is this Job's own and closed only here.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Lets the suspended program `pid` run: resumes its threads (a program
/// started suspended has one).
#[cfg(windows)]
fn resume(pid: u32) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};
    // SAFETY: plain calls; every handle is closed before return.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..std::mem::zeroed()
        };
        let mut resumed = false;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == pid {
                let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                if !thread.is_null() {
                    resumed |= ResumeThread(thread) != u32::MAX;
                    CloseHandle(thread);
                }
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
        if resumed {
            Ok(())
        } else {
            Err(std::io::Error::other("could not let the program start"))
        }
    }
}
