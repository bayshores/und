//! Keeps a program und started from outliving und.
//!
//! Every program `agents` starts (an agent, or an agent's `--version`)
//! goes through `spawn`, which ties it to und as far as the system
//! allows, and lists it until its run ends, so `stop_all` can stop it.
//!
//! What holds when und itself ends without stopping the program first
//! (it is killed, it crashes, or it exits from a signal handler):
//!
//! - Windows: the program is started suspended, put into a Job object
//!   that kills everything in it when its last handle closes, and only
//!   then let run, so everything it starts is in the Job too. und holds
//!   the only handle, and the system closes it when und ends in any way.
//!   The Job is also closed at the end of each run, so nothing the
//!   program left behind outlives the run.
//! - Linux: the program gets the parent-death signal (SIGKILL), set
//!   between `fork` and `exec`; when und was already gone by then, the
//!   program does not start. The signal follows the thread that started
//!   the program, which in und waits for it until the run ends. It reaches
//!   only the program itself, so the watchdog below is used as well.
//! - Linux and macOS: a small watchdog (`/bin/sh`, in a process group of
//!   its own) reads a pipe that only und holds open. When und ends in any
//!   way the pipe closes, and the watchdog kills the program's whole
//!   process group, which holds everything it started that did not leave
//!   the group on purpose.
//!
//! The limits, on Linux and macOS: a program that moves itself into a
//! new process group or session (a daemon, `setsid`) is not reached by
//! the watchdog. A kill of the watchdog itself (`kill -9` on it, or on
//! every process of the user) leaves the program running when und ends
//! later. On macOS, which has no parent-death signal, a program started
//! in the moment between its own start and the watchdog's has no
//! watchdog yet. On Windows, a program that breaks away from the Job is
//! refused, since the Job does not allow it.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Set by `stop_all`: no program starts after it.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// The programs running now, with their task folders.
static RUNNING: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

struct Entry {
    id: u64,
    /// The program's process id, and on Unix its process group.
    pid: u32,
    folder: PathBuf,
    /// The run is ending: its `Guard` is ending the program and removing
    /// the folder, and may have closed the Job already.
    done: bool,
    /// The Job's handle, as a number, while the `Guard` holds it open.
    #[cfg(windows)]
    job: Option<usize>,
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

fn running() -> MutexGuard<'static, Vec<Entry>> {
    RUNNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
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
    let running = running();
    STOPPED.store(true, Ordering::SeqCst);
    for entry in running.iter().filter(|entry| !entry.done) {
        #[cfg(windows)]
        match entry.job {
            // SAFETY: the `Guard` that owns the handle marks its entry
            // done, under this same lock, before it closes the handle, and
            // done entries are skipped here.
            Some(job) => unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(job as _, 1);
            },
            None => taskkill(entry.pid),
        }
        #[cfg(unix)]
        kill_group(entry.pid);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    for entry in running.iter() {
        remove_folder(
            &entry.folder,
            deadline.saturating_duration_since(Instant::now()),
        );
    }
}

/// What ties one started program to und; ends the tie when dropped.
pub(super) struct Guard {
    id: u64,
    pid: u32,
    folder: PathBuf,
    #[cfg(unix)]
    watchdog: Option<Child>,
    #[cfg(windows)]
    job: Option<Job>,
}

/// Starts `command` (already given its folder and process group by
/// `isolate`) for a run whose task folder is `folder`.
pub(super) fn spawn(command: &mut Command, folder: &Path) -> std::io::Result<(Child, Guard)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if stopped() {
        return Err(stopping());
    }
    #[cfg(target_os = "linux")]
    die_with_parent(command);
    #[cfg(windows)]
    let (mut child, job) = {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_SUSPENDED;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // No Job (a system that refuses one): `kill` falls back to
        // `taskkill`, and nothing holds when und is killed.
        let job = Job::new().ok();
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        let mut child = command.spawn()?;
        let job = job.filter(|job| job.assign(&child));
        if let Err(error) = resume(child.id()) {
            if let Some(job) = &job {
                job.terminate();
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        (child, job)
    };
    #[cfg(not(windows))]
    let mut child = command.spawn()?;
    let guard = Guard {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        pid: child.id(),
        folder: folder.to_path_buf(),
        #[cfg(unix)]
        watchdog: watchdog(child.id()).ok(),
        #[cfg(windows)]
        job,
    };
    let mut list = running();
    // `stop_all` ran while the program started: it ends at once.
    if stopped() {
        drop(list);
        guard.kill(&mut child);
        let _ = child.wait();
        return Err(stopping());
    }
    list.push(Entry {
        id: guard.id,
        pid: guard.pid,
        folder: folder.to_path_buf(),
        done: false,
        #[cfg(windows)]
        job: guard.job.as_ref().map(|job| job.0 as usize),
    });
    Ok((child, guard))
}

fn stopping() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "und is stopping")
}

impl Guard {
    /// Kills the running program and everything it started.
    pub(super) fn kill(&self, child: &mut Child) {
        #[cfg(windows)]
        match &self.job {
            Some(job) => job.terminate(),
            None => taskkill(self.pid),
        }
        #[cfg(unix)]
        kill_group(self.pid);
        let _ = child.kill();
    }

    /// Kills what the program left behind after it ended: its process
    /// group on Unix, its Job on Windows (nothing without one).
    pub(super) fn kill_leftovers(&self) {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.terminate();
        }
        #[cfg(unix)]
        kill_group(self.pid);
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Marked first, so `stop_all` leaves the program (and the Job's
        // handle) alone from here on; taken off the list only once the
        // task folder is gone, so an exit in between still removes it.
        if let Some(entry) = running().iter_mut().find(|entry| entry.id == self.id) {
            entry.done = true;
        }
        #[cfg(unix)]
        if let Some(mut watchdog) = self.watchdog.take() {
            // Killed before its pipe closes, so it never acts.
            let _ = watchdog.kill();
            let _ = watchdog.wait();
        }
        // The Job closes here, and with it whatever is still in it.
        #[cfg(windows)]
        drop(self.job.take());
        remove_folder(&self.folder, Duration::from_secs(2));
        running().retain(|entry| entry.id != self.id);
    }
}

/// Kills the process group the program leads (Unix). The group was made
/// at start (`isolate`), so this reaches the programs it started too.
#[cfg(unix)]
pub(super) fn kill_group(pid: u32) {
    if let Ok(pid) = i32::try_from(pid) {
        // SAFETY: `kill` only sends a signal; a negative id names the
        // process group, which is the one und made for this program.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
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
                return Err(std::io::Error::other("und has ended"));
            }
            Ok(())
        });
    }
}

/// Unix: starts the watchdog of the process group `group`. It waits for
/// its standard input to close, which happens when und ends (the pipe's
/// other end is und's alone, and is not passed to any program), and then
/// kills the group. Its own process group keeps a Ctrl-C in the terminal
/// from reaching it.
#[cfg(unix)]
fn watchdog(group: u32) -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    Command::new("/bin/sh")
        .args([
            "-c",
            "trap '' HUP INT TERM; while read -r line; do :; done; kill -9 -\"$1\" 2>/dev/null",
            "und-watchdog",
            &group.to_string(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .current_dir("/")
        .process_group(0)
        .spawn()
}

/// Windows without a Job: `taskkill /T` follows the parent links down
/// from the program. Its full path, so a `taskkill` in the project cannot
/// stand in.
#[cfg(windows)]
fn taskkill(pid: u32) {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let taskkill = std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("taskkill.exe"))
        .unwrap_or_else(|| PathBuf::from("taskkill.exe"));
    let started = Command::new(taskkill)
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    // A stuck `taskkill` must not hang a stop: it gets 5 seconds.
    if let Ok(mut taskkill) = started {
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(taskkill.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = taskkill.kill();
        let _ = taskkill.wait();
    }
}

/// A Job object that kills every process in it when its handle closes.
#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);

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
