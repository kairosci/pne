//! Node-compatible process state, environment, and child process interfaces.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Output, Stdio};

use serde_json::Value;
use thiserror::Error;

/// Returns the real user ID on POSIX systems.
#[cfg(unix)]
pub fn user_id() -> u32 {
    // SAFETY: `getuid` has no preconditions and returns the calling process ID.
    unsafe { libc::getuid() }
}

/// Returns the effective user ID on POSIX systems.
#[cfg(unix)]
pub fn effective_user_id() -> u32 {
    // SAFETY: `geteuid` has no preconditions and returns the calling process ID.
    unsafe { libc::geteuid() }
}

/// Returns the real group ID on POSIX systems.
#[cfg(unix)]
pub fn group_id() -> u32 {
    // SAFETY: `getgid` has no preconditions and returns the calling process ID.
    unsafe { libc::getgid() }
}

/// Returns the effective group ID on POSIX systems.
#[cfg(unix)]
pub fn effective_group_id() -> u32 {
    // SAFETY: `getegid` has no preconditions and returns the calling process ID.
    unsafe { libc::getegid() }
}

/// Returns the parent process ID on POSIX systems.
#[cfg(unix)]
pub fn parent_process_id() -> libc::pid_t {
    // SAFETY: `getppid` has no preconditions and returns the parent process ID.
    unsafe { libc::getppid() }
}

/// Returns the supplementary group IDs on POSIX systems.
///
/// # Errors
///
/// Returns the operating-system error if the group list cannot be read.
///
/// # Panics
///
/// This function does not panic.
#[cfg(unix)]
pub fn supplementary_group_ids() -> std::io::Result<Vec<libc::gid_t>> {
    for _ in 0..3 {
        // SAFETY: a zero count with a null pointer asks for the required size.
        let count = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
        if count < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let count = usize::try_from(count).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid supplementary group count",
            )
        })?;
        let mut groups = vec![0 as libc::gid_t; count];
        let capacity = libc::c_int::try_from(groups.len()).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "too many supplementary groups",
            )
        })?;
        // SAFETY: `groups` has `capacity` writable gid entries, and the count
        // matches the allocation. A concurrent group-list change may fail;
        // retrying handles growth between the size query and this call.
        let written = unsafe { libc::getgroups(capacity, groups.as_mut_ptr()) };
        if written >= 0 {
            groups.truncate(written as usize);
            return Ok(groups);
        }
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EINVAL) {
            return Err(error);
        }
    }
    Err(std::io::Error::other(
        "supplementary group list changed repeatedly while being read",
    ))
}

/// User and system CPU time used by the current process, in microseconds.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CpuUsage {
    /// CPU time spent executing user code.
    pub user: u64,
    /// CPU time spent executing system code.
    pub system: u64,
}

/// Resource counters for the current process, using Node-compatible units.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProcessResourceUsage {
    /// User CPU time in microseconds.
    pub user_cpu_time: u64,
    /// System CPU time in microseconds.
    pub system_cpu_time: u64,
    /// Peak resident memory in kibibytes.
    pub max_rss: u64,
    /// Shared memory size; currently zero on supported platforms.
    pub shared_memory_size: u64,
    /// Unshared data size; currently zero on supported platforms.
    pub unshared_data_size: u64,
    /// Unshared stack size; currently zero on supported platforms.
    pub unshared_stack_size: u64,
    /// Minor page faults.
    pub minor_page_fault: u64,
    /// Major page faults.
    pub major_page_fault: u64,
    /// Swaps.
    pub swapped_out: u64,
    /// Filesystem input operations.
    pub fs_read: u64,
    /// Filesystem output operations.
    pub fs_write: u64,
    /// IPC messages sent.
    pub ipc_sent: u64,
    /// IPC messages received.
    pub ipc_received: u64,
    /// Signals received.
    pub signals_count: u64,
    /// Voluntary context switches.
    pub voluntary_context_switches: u64,
    /// Involuntary context switches.
    pub involuntary_context_switches: u64,
}

/// Returns the free memory currently available to the process, in bytes.
///
/// On Linux, the result is limited by the current cgroup when a memory limit is
/// available. Unsupported targets return zero.
///
/// # Errors
///
/// This function has no error condition; unavailable readings return zero.
///
/// # Panics
///
/// This function does not panic.
pub fn available_memory() -> u64 {
    process_memory_snapshot().0
}

/// Returns the memory limit imposed on the process, in bytes.
///
/// Returns zero when no limit is imposed or the limit is unknown.
///
/// # Errors
///
/// This function has no error condition; unavailable readings return zero.
///
/// # Panics
///
/// This function does not panic.
pub fn constrained_memory() -> u64 {
    process_memory_snapshot().1
}

/// Returns the current process resident set size in bytes.
///
/// Unsupported targets return zero.
///
/// # Errors
///
/// This function has no error condition; unavailable readings return zero.
///
/// # Panics
///
/// This function does not panic.
#[cfg(any(unix, windows))]
pub fn resident_set_size() -> u64 {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

    let Ok(mut system) = System::new() else {
        return 0;
    };
    let pid = Pid::from_u32(std::process::id());
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_memory(),
    );
    system.process(pid).map_or(0, sysinfo::Process::memory)
}

#[cfg(not(any(unix, windows)))]
/// Returns the current process resident set size in bytes.
///
/// Unsupported targets return zero.
///
/// # Errors
///
/// This function has no error condition; unavailable readings return zero.
///
/// # Panics
///
/// This function does not panic.
pub fn resident_set_size() -> u64 {
    0
}

#[cfg(any(unix, windows))]
fn process_memory_snapshot() -> (u64, u64) {
    use sysinfo::{MemoryRefreshKind, System};

    let Ok(mut system) = System::new() else {
        return (0, 0);
    };
    system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    let available_memory = system.available_memory();
    #[cfg(target_os = "linux")]
    if let Some(limits) = system.cgroup_limits() {
        return (
            available_memory.min(limits.free_memory),
            limits.total_memory,
        );
    }
    (available_memory, 0)
}

#[cfg(not(any(unix, windows)))]
fn process_memory_snapshot() -> (u64, u64) {
    (0, 0)
}

/// Returns resource counters for the current POSIX process.
///
/// Android is excluded to match Node.js, which does not provide this API there.
///
/// # Errors
///
/// Returns an operating-system error if `getrusage` fails.
///
/// # Panics
///
/// This function does not panic.
#[cfg(all(unix, not(target_os = "android")))]
pub fn resource_usage() -> std::io::Result<ProcessResourceUsage> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: `getrusage` initializes the provided structure on success, and
    // the pointer remains valid for the duration of the call.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the successful call initialized all fields in `rusage`.
    let usage = unsafe { usage.assume_init() };
    let max_rss = counter_to_u64(usage.ru_maxrss);
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let max_rss = max_rss / 1024;
    Ok(ProcessResourceUsage {
        user_cpu_time: timeval_to_microseconds(usage.ru_utime),
        system_cpu_time: timeval_to_microseconds(usage.ru_stime),
        max_rss,
        shared_memory_size: counter_to_u64(usage.ru_ixrss),
        unshared_data_size: counter_to_u64(usage.ru_idrss),
        unshared_stack_size: counter_to_u64(usage.ru_isrss),
        minor_page_fault: counter_to_u64(usage.ru_minflt),
        major_page_fault: counter_to_u64(usage.ru_majflt),
        swapped_out: counter_to_u64(usage.ru_nswap),
        fs_read: counter_to_u64(usage.ru_inblock),
        fs_write: counter_to_u64(usage.ru_oublock),
        ipc_sent: counter_to_u64(usage.ru_msgsnd),
        ipc_received: counter_to_u64(usage.ru_msgrcv),
        signals_count: counter_to_u64(usage.ru_nsignals),
        voluntary_context_switches: counter_to_u64(usage.ru_nvcsw),
        involuntary_context_switches: counter_to_u64(usage.ru_nivcsw),
    })
}

#[cfg(unix)]
fn counter_to_u64(value: libc::c_long) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// Returns current process CPU time in microseconds.
///
/// # Errors
///
/// Returns an operating-system error if process CPU time cannot be queried.
///
/// # Panics
///
/// This function does not panic.
pub fn cpu_usage() -> std::io::Result<CpuUsage> {
    #[cfg(unix)]
    {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        // SAFETY: `getrusage` initializes the provided structure on success,
        // and the pointer remains valid for the duration of the call.
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the successful call initialized all fields in `rusage`.
        let usage = unsafe { usage.assume_init() };
        Ok(CpuUsage {
            user: timeval_to_microseconds(usage.ru_utime),
            system: timeval_to_microseconds(usage.ru_stime),
        })
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: each output pointer refers to a writable FILETIME value, and
        // the pseudo-handle returned by GetCurrentProcess is valid for this query.
        if unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(CpuUsage {
            user: filetime_to_microseconds(user),
            system: filetime_to_microseconds(kernel),
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "process CPU time is unsupported on this target",
        ))
    }
}

#[cfg(unix)]
fn timeval_to_microseconds(value: libc::timeval) -> u64 {
    u64::try_from(value.tv_sec)
        .unwrap_or(0)
        .saturating_mul(1_000_000)
        .saturating_add(u64::try_from(value.tv_usec).unwrap_or(0))
}

#[cfg(windows)]
fn filetime_to_microseconds(value: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    let ticks = (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime);
    ticks / 10
}

/// A point-in-time snapshot of the current process metadata and environment.
///
/// The argument vector includes the program path at index zero when the host platform
/// supplies it, matching Node's `process.argv` layout.
///
/// # Examples
///
/// Capture the current process and inspect its PID and working directory.
///
/// # Errors
///
/// Capture returns [`ProcessInfoError`] when the working directory or executable path
/// cannot be read.
///
/// # Panics
///
/// Capture and access do not panic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProcessInfo {
    process_id: u32,
    current_directory: PathBuf,
    executable: PathBuf,
    arguments: Vec<OsString>,
    environment: BTreeMap<OsString, OsString>,
}

impl ProcessInfo {
    /// Captures the current process identity, paths, arguments, and environment.
    ///
    /// # Examples
    ///
    /// Create a snapshot before passing process values to a runtime context.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessInfoError::CurrentDirectory`] or [`ProcessInfoError::Executable`]
    /// when the corresponding operating-system query fails.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn capture() -> Result<Self, ProcessInfoError> {
        Ok(Self {
            process_id: std::process::id(),
            current_directory: std::env::current_dir()
                .map_err(ProcessInfoError::CurrentDirectory)?,
            executable: std::env::current_exe().map_err(ProcessInfoError::Executable)?,
            arguments: std::env::args_os().collect(),
            environment: std::env::vars_os().collect(),
        })
    }

    /// Returns the operating-system process identifier.
    ///
    /// # Examples
    ///
    /// Read the PID for process diagnostics.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub const fn process_id(&self) -> u32 {
        self.process_id
    }

    /// Returns the current working directory captured with this snapshot.
    ///
    /// # Examples
    ///
    /// Use the path as the initial working directory for child commands.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn current_directory(&self) -> &Path {
        &self.current_directory
    }

    /// Returns the executable path captured with this snapshot.
    ///
    /// # Examples
    ///
    /// Read the executable path for a `process.execPath` equivalent.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn executable(&self) -> &Path {
        &self.executable
    }

    /// Returns the captured argument vector, including argv zero when supplied by the host.
    ///
    /// # Examples
    ///
    /// Inspect the executable path at index zero when the vector is nonempty.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn arguments(&self) -> &[OsString] {
        &self.arguments
    }

    /// Returns the captured environment variables without lossy Unicode conversion.
    ///
    /// # Examples
    ///
    /// Query the snapshot with an [`OsStr`] key.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn environment(&self) -> &BTreeMap<OsString, OsString> {
        &self.environment
    }

    /// Returns one captured environment value by its operating-system string key.
    ///
    /// # Examples
    ///
    /// Query `PATH` using `OsStr` rather than assuming environment values are UTF-8.
    ///
    /// # Errors
    ///
    /// This method has no error condition; an absent key returns `None`.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn environment_variable(&self, key: impl AsRef<OsStr>) -> Option<&OsStr> {
        self.environment.get(key.as_ref()).map(OsString::as_os_str)
    }
}

/// Failure to capture process metadata.
///
/// # Examples
///
/// Match the path query that failed when constructing [`ProcessInfo`].
///
/// # Errors
///
/// This type is returned by [`ProcessInfo::capture`].
///
/// # Panics
///
/// This enum cannot panic.
#[derive(Debug, Error)]
pub enum ProcessInfoError {
    /// The current working directory could not be read.
    #[error("could not read current working directory: {0}")]
    CurrentDirectory(#[source] std::io::Error),
    /// The current executable path could not be read.
    #[error("could not read current executable path: {0}")]
    Executable(#[source] std::io::Error),
}

/// Configures and executes a child process while capturing its output.
///
/// This corresponds to the synchronous command path used by Node's `child_process`
/// utilities. Environment variables are inherited unless [`Self::clear_environment`]
/// is called.
///
/// # Examples
///
/// Create a command with [`Self::new`], append arguments, then call [`Self::output`].
///
/// # Errors
///
/// [`Self::output`] returns [`ProcessError`] when the operating system cannot start it.
///
/// # Panics
///
/// This builder does not panic.
#[derive(Debug)]
pub struct ProcessCommandBuilder {
    command: Command,
}

impl ProcessCommandBuilder {
    /// Creates a child process command for the given executable.
    ///
    /// # Examples
    ///
    /// Use the current executable when creating a self-contained process probe.
    ///
    /// # Errors
    ///
    /// This method has no error condition; executable lookup errors occur in [`Self::output`].
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn new(program: impl AsRef<OsStr>) -> Self {
        Self {
            command: Command::new(program),
        }
    }

    /// Appends one argument without shell interpretation.
    ///
    /// # Examples
    ///
    /// Add `--version` as a single literal argument.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn argument(mut self, argument: impl AsRef<OsStr>) -> Self {
        self.command.arg(argument);
        self
    }

    /// Sets the child process working directory.
    ///
    /// # Examples
    ///
    /// Set a package root as the command's current directory.
    ///
    /// # Errors
    ///
    /// A missing or inaccessible directory is returned by [`Self::output`].
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn current_directory(mut self, directory: impl AsRef<Path>) -> Self {
        self.command.current_dir(directory);
        self
    }

    /// Adds or replaces a child environment variable.
    ///
    /// # Examples
    ///
    /// Inject `NODE_ENV=production` into the child.
    ///
    /// # Errors
    ///
    /// Invalid environment values are reported by [`Self::output`].
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn environment_variable(
        mut self,
        key: impl AsRef<OsStr>,
        value: impl AsRef<OsStr>,
    ) -> Self {
        self.command.env(key, value);
        self
    }

    /// Removes inherited environment variables before applying explicit values.
    ///
    /// # Examples
    ///
    /// Call this before [`Self::environment_variable`] to create a controlled environment.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn clear_environment(mut self) -> Self {
        self.command.env_clear();
        self
    }

    /// Executes the command and captures stdout, stderr, and exit status.
    ///
    /// # Examples
    ///
    /// Inspect [`ProcessOutput::success`] and [`ProcessOutput::stdout`] after execution.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::Spawn`] if the process cannot be started or reaped.
    /// A nonzero child exit is represented in the returned status, not as this error.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn output(mut self) -> Result<ProcessOutput, ProcessError> {
        self.command
            .output()
            .map(ProcessOutput::from)
            .map_err(ProcessError::Spawn)
    }

    /// Starts the command with piped standard streams and returns its live handle.
    ///
    /// # Examples
    ///
    /// Use [`ChildProcess::stdout`] to read output before awaiting [`ChildProcess::wait`].
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::Spawn`] when the operating system cannot start the process.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn spawn(mut self) -> Result<ChildProcess, ProcessError> {
        self.command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        self.command
            .spawn()
            .map(|child| ChildProcess { child })
            .map_err(ProcessError::Spawn)
    }
}

/// A running child process with piped standard streams.
///
/// # Examples
///
/// Read from [`Self::stdout`] and then call [`Self::wait`] to collect its exit status.
///
/// # Errors
///
/// Waiting, polling, or killing returns [`ProcessError`] when the operating system reports
/// an I/O failure.
///
/// # Panics
///
/// This type's operations do not panic.
#[derive(Debug)]
pub struct ChildProcess {
    child: Child,
}

impl ChildProcess {
    /// Returns the operating-system process identifier.
    ///
    /// # Examples
    ///
    /// Record the child identifier for process monitoring.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Returns the child's piped standard input while it remains open.
    ///
    /// # Examples
    ///
    /// Write input bytes before closing the returned stream.
    ///
    /// # Errors
    ///
    /// This method has no error condition; a missing pipe returns `None`.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn stdin(&mut self) -> Option<&mut ChildStdin> {
        self.child.stdin.as_mut()
    }

    /// Returns the child's piped standard output while it remains open.
    ///
    /// # Examples
    ///
    /// Read bytes from the child as it produces output.
    ///
    /// # Errors
    ///
    /// This method has no error condition; a missing pipe returns `None`.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn stdout(&mut self) -> Option<&mut ChildStdout> {
        self.child.stdout.as_mut()
    }

    /// Returns the child's piped standard error while it remains open.
    ///
    /// # Examples
    ///
    /// Read diagnostic output separately from standard output.
    ///
    /// # Errors
    ///
    /// This method has no error condition; a missing pipe returns `None`.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn stderr(&mut self) -> Option<&mut ChildStderr> {
        self.child.stderr.as_mut()
    }

    /// Checks whether the child has exited without blocking.
    ///
    /// # Examples
    ///
    /// Poll a child while servicing other runtime work.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::Operation`] if the operating system cannot read its state.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn try_wait(&mut self) -> Result<Option<ProcessStatus>, ProcessError> {
        self.child
            .try_wait()
            .map(|status| status.map(ProcessStatus::from))
            .map_err(|source| ProcessError::Operation {
                operation: "poll",
                source,
            })
    }

    /// Terminates the child process.
    ///
    /// # Examples
    ///
    /// Call `kill` to stop a child that exceeded its allowed work.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::Operation`] when the process cannot be terminated.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn kill(&mut self) -> Result<(), ProcessError> {
        self.child.kill().map_err(|source| ProcessError::Operation {
            operation: "kill",
            source,
        })
    }

    /// Waits for the child process to exit and returns its status.
    ///
    /// # Examples
    ///
    /// Consume the handle after its output streams have been drained.
    ///
    /// # Errors
    ///
    /// Returns [`ProcessError::Operation`] when the operating system cannot wait for the child.
    ///
    /// # Panics
    ///
    /// This method does not panic.
    pub fn wait(mut self) -> Result<ProcessStatus, ProcessError> {
        self.child
            .wait()
            .map(ProcessStatus::from)
            .map_err(|source| ProcessError::Operation {
                operation: "wait",
                source,
            })
    }
}

/// Exit status of a completed child process.
///
/// # Examples
///
/// Check [`Self::success`] and [`Self::status`] after a child exits.
///
/// # Errors
///
/// This value has no error condition.
///
/// # Panics
///
/// Accessing this value does not panic.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProcessStatus {
    /// Whether the process exited with status zero.
    pub success: bool,
    /// Exit code when the process exited normally, or `None` when terminated by a signal.
    pub status: Option<i32>,
}

impl From<std::process::ExitStatus> for ProcessStatus {
    fn from(status: std::process::ExitStatus) -> Self {
        Self {
            success: status.success(),
            status: status.code(),
        }
    }
}

/// Captured child process output and termination status.
///
/// # Examples
///
/// Check `success` and decode `stdout` after running a command.
///
/// # Errors
///
/// This value has no error condition.
///
/// # Panics
///
/// Accessing this value does not panic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProcessOutput {
    /// Whether the process exited with status zero.
    pub success: bool,
    /// Exit code when the process exited normally, or `None` when terminated by a signal.
    pub status: Option<i32>,
    /// Captured standard output bytes.
    pub stdout: Vec<u8>,
    /// Captured standard error bytes.
    pub stderr: Vec<u8>,
}

impl From<Output> for ProcessOutput {
    fn from(output: Output) -> Self {
        Self {
            success: output.status.success(),
            status: output.status.code(),
            stdout: output.stdout,
            stderr: output.stderr,
        }
    }
}

/// Failure to start or collect a child process.
#[derive(Debug, Error)]
pub enum ProcessError {
    /// The operating system could not start or wait for the command.
    #[error("child process could not be completed: {0}")]
    Spawn(#[source] std::io::Error),
    /// An operating-system process operation failed.
    #[error("child process {operation} failed: {source}")]
    Operation {
        /// Name of the failed process operation.
        operation: &'static str,
        /// Operating-system error.
        #[source]
        source: std::io::Error,
    },
}

/// Runs package install lifecycle scripts in isolated child processes.
///
/// The executor gives each hook the package directory as its working directory,
/// an explicit environment, and a stable `PATH` order with package-local binaries
/// before the captured system path.
///
/// # Examples
///
/// Create an executor for a staged package directory and call [`Self::run_manifest`].
///
/// # Errors
///
/// Manifest decoding, process creation, invalid paths, and nonzero hook exits return
/// [`LifecycleError`].
///
/// # Panics
///
/// This type's operations do not panic.
#[derive(Clone, Debug)]
pub struct LifecycleExecutor {
    package_directory: PathBuf,
    path_entries: Vec<PathBuf>,
    shell: Option<OsString>,
    environment: BTreeMap<OsString, OsString>,
    system_path: Option<OsString>,
}

impl LifecycleExecutor {
    /// Creates an executor rooted at the staged package directory.
    ///
    /// The local binary directories are placed before the environment's current
    /// `PATH`; changing the host environment after construction will not reorder it.
    ///
    /// # Examples
    ///
    /// Construct this value before executing package lifecycle hooks.
    ///
    /// # Errors
    ///
    /// This method has no error condition.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn new(package_directory: impl Into<PathBuf>) -> Self {
        let package_directory = package_directory.into();
        let path_entries = vec![
            package_directory.join("node_modules").join(".bin"),
            package_directory.join(".bin"),
        ];
        let system_path = std::env::var_os("PATH");
        let mut environment = BTreeMap::new();
        for key in [
            "HOME",
            "TMPDIR",
            "TEMP",
            "TMP",
            "USER",
            "SystemRoot",
            "ComSpec",
        ] {
            if let Some(value) = std::env::var_os(key) {
                environment.insert(OsString::from(key), value);
            }
        }
        Self {
            package_directory,
            path_entries,
            shell: None,
            environment,
            system_path,
        }
    }

    /// Selects the executable used to interpret lifecycle scripts.
    ///
    /// The executable receives the platform's standard command-string option. When this
    /// value is absent, the executor uses the host's configured shell or its conventional
    /// command name.
    ///
    /// # Examples
    ///
    /// Configure an available POSIX shell with `executor.shell("sh")`.
    ///
    /// # Errors
    ///
    /// This method has no error condition. Executable lookup errors are returned by
    /// [`Self::run_manifest`].
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn shell(mut self, executable: impl Into<OsString>) -> Self {
        self.shell = Some(executable.into());
        self
    }

    /// Adds an environment variable that every hook receives.
    ///
    /// # Examples
    ///
    /// Inject an internal package-store path for install scripts.
    ///
    /// # Errors
    ///
    /// This method has no error condition; invalid environment names are rejected by the OS
    /// when a child is started and returned as [`LifecycleError::Spawn`].
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn environment_variable(
        mut self,
        key: impl Into<OsString>,
        value: impl Into<OsString>,
    ) -> Self {
        self.environment.insert(key.into(), value.into());
        self
    }

    /// Adds a directory to the front of the hook `PATH`.
    ///
    /// # Examples
    ///
    /// Put a project-level executable directory ahead of system tools.
    ///
    /// # Errors
    ///
    /// This method has no error condition; path joining errors are returned by
    /// [`Self::run_manifest`].
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn path_entry(mut self, path: impl Into<PathBuf>) -> Self {
        self.path_entries.insert(0, path.into());
        self
    }

    /// Reads a package manifest and runs `preinstall`, `install`, and `postinstall` scripts.
    ///
    /// Hooks run sequentially in separate child processes. If any hook fails, later hooks
    /// are skipped and the returned error includes the failing hook and its exit status.
    ///
    /// # Examples
    ///
    /// Call with the `package.json` path inside an unpublished staging directory.
    ///
    /// # Errors
    ///
    /// Returns [`LifecycleError`] for I/O, JSON, script shape, spawn, or child exit failures.
    ///
    /// # Panics
    ///
    /// This method never panics.
    pub fn run_manifest(&self, manifest_path: &Path) -> Result<(), LifecycleError> {
        let source = std::fs::read_to_string(manifest_path).map_err(LifecycleError::Io)?;
        let manifest: Value = serde_json::from_str(&source).map_err(LifecycleError::Json)?;
        let package_name = manifest
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let package_json = std::fs::canonicalize(manifest_path).map_err(LifecycleError::Io)?;
        let package_environment = package_environment(&manifest, package_name, &package_json);
        let Some(scripts) = manifest.get("scripts") else {
            return Ok(());
        };
        let scripts = scripts.as_object().ok_or(LifecycleError::InvalidScripts)?;
        for event in ["preinstall", "install", "postinstall"] {
            let Some(script) = scripts.get(event) else {
                continue;
            };
            let script = script
                .as_str()
                .ok_or_else(|| LifecycleError::InvalidScript(event.to_owned()))?;
            self.run_script(&package_environment, event, script)?;
        }
        Ok(())
    }

    fn run_script(
        &self,
        package_environment: &BTreeMap<OsString, OsString>,
        event: &str,
        script: &str,
    ) -> Result<(), LifecycleError> {
        let path = self.path_value()?;
        let mut command = shell_command(script, self.shell.as_deref());
        command
            .current_dir(&self.package_directory)
            .env_clear()
            .envs(&self.environment)
            .envs(package_environment)
            .env("PATH", path)
            .env("npm_lifecycle_event", event);
        let status = command.status().map_err(|source| LifecycleError::Spawn {
            event: event.to_owned(),
            source,
        })?;
        if !status.success() {
            return Err(LifecycleError::Failed {
                event: event.to_owned(),
                status: status.code(),
            });
        }
        Ok(())
    }

    fn path_value(&self) -> Result<OsString, LifecycleError> {
        let mut entries = self.path_entries.clone();
        if let Some(system_path) = &self.system_path {
            entries.extend(std::env::split_paths(system_path));
        }
        std::env::join_paths(entries).map_err(LifecycleError::Path)
    }
}

fn package_environment(
    manifest: &Value,
    package_name: &str,
    package_json: &Path,
) -> BTreeMap<OsString, OsString> {
    let mut variables = BTreeMap::new();
    insert_environment_value(
        &mut variables,
        "npm_package_name",
        &Value::String(package_name.to_owned()),
    );
    let version = manifest
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or_default();
    insert_environment_value(
        &mut variables,
        "npm_package_version",
        &Value::String(version.to_owned()),
    );
    variables.insert(
        OsString::from("npm_package_json"),
        package_json.as_os_str().to_owned(),
    );
    for field in ["bin", "engines", "config"] {
        let Some(value) = manifest.get(field) else {
            continue;
        };
        let prefix = format!("npm_package_{field}");
        if field == "bin"
            && let Some(target) = value.as_str()
        {
            let command = package_name.rsplit('/').next().unwrap_or(package_name);
            insert_environment_value(
                &mut variables,
                &format!("{prefix}_{}", environment_key(command)),
                &Value::String(target.to_owned()),
            );
            continue;
        }
        flatten_environment_value(&mut variables, &prefix, value);
    }
    variables
}

fn flatten_environment_value(
    variables: &mut BTreeMap<OsString, OsString>,
    prefix: &str,
    value: &Value,
) {
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            flatten_environment_value(
                variables,
                &format!("{prefix}_{}", environment_key(key)),
                value,
            );
        }
    } else {
        insert_environment_value(variables, prefix, value);
    }
}

fn insert_environment_value(
    variables: &mut BTreeMap<OsString, OsString>,
    key: &str,
    value: &Value,
) {
    let value = match value {
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => return,
    };
    variables.insert(OsString::from(key), OsString::from(value));
}

fn environment_key(key: &str) -> String {
    key.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(unix)]
fn shell_command(script: &str, configured_shell: Option<&OsStr>) -> Command {
    let shell = configured_shell
        .map(OsStr::to_os_string)
        .or_else(|| std::env::var_os("SHELL"))
        .unwrap_or_else(|| OsString::from("sh"));
    let mut command = Command::new(shell);
    command.arg("-c").arg(script);
    command
}

#[cfg(windows)]
fn shell_command(script: &str, configured_shell: Option<&OsStr>) -> Command {
    let shell = configured_shell
        .map(OsStr::to_os_string)
        .or_else(|| std::env::var_os("ComSpec"))
        .unwrap_or_else(|| OsString::from("cmd.exe"));
    let mut command = Command::new(shell);
    command.arg("/D").arg("/S").arg("/C").arg(script);
    command
}

#[cfg(not(any(unix, windows)))]
fn shell_command(script: &str, configured_shell: Option<&OsStr>) -> Command {
    let mut command = Command::new(configured_shell.unwrap_or_else(|| OsStr::new("sh")));
    command.arg("-c").arg(script);
    command
}

/// A lifecycle script could not be validated or completed.
#[derive(Debug, Error)]
pub enum LifecycleError {
    /// Reading the package manifest failed.
    #[error("could not read package manifest: {0}")]
    Io(#[source] std::io::Error),
    /// The package manifest is not valid JSON.
    #[error("package manifest is not valid JSON: {0}")]
    Json(#[source] serde_json::Error),
    /// The manifest's `scripts` property is not an object.
    #[error("package scripts must be an object")]
    InvalidScripts,
    /// A lifecycle script value is not a string.
    #[error("lifecycle script {0} must be a string")]
    InvalidScript(String),
    /// The process environment could not encode the hook search path.
    #[error("could not construct lifecycle PATH: {0}")]
    Path(#[source] std::env::JoinPathsError),
    /// The operating system could not start a lifecycle shell.
    #[error("could not start lifecycle hook {event}: {source}")]
    Spawn {
        /// Lifecycle event name.
        event: String,
        /// Operating system error returned by process creation.
        #[source]
        source: std::io::Error,
    },
    /// A lifecycle hook returned a nonzero exit status.
    #[error("lifecycle hook {event} failed with status {status:?}")]
    Failed {
        /// Lifecycle event name.
        event: String,
        /// Child exit code, if the process exited normally.
        status: Option<i32>,
    },
}
