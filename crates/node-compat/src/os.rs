//! Operating-system properties exposed by Node-compatible tooling.
#![warn(missing_docs)]

#[cfg(unix)]
use std::ffi::{CStr, OsStr};
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// Returns the Node.js platform identifier for the compilation target.
///
/// # Examples
///
/// `platform()` returns values such as `linux`, `darwin`, or `win32`.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub const fn platform() -> &'static str {
    #[cfg(target_os = "windows")]
    return "win32";
    #[cfg(target_os = "macos")]
    return "darwin";
    #[cfg(target_os = "linux")]
    return "linux";
    #[cfg(target_os = "freebsd")]
    return "freebsd";
    #[cfg(target_os = "openbsd")]
    return "openbsd";
    #[cfg(target_os = "netbsd")]
    return "netbsd";
    #[cfg(target_os = "dragonfly")]
    return "dragonfly";
    #[cfg(target_os = "android")]
    return "android";
    #[cfg(target_os = "illumos")]
    return "sunos";
    #[cfg(target_os = "solaris")]
    return "sunos";
    #[allow(unreachable_code)]
    "unknown"
}

/// Returns the Node.js architecture identifier for the compilation target.
///
/// # Examples
///
/// `architecture()` returns values such as `x64` or `arm64`.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub const fn architecture() -> &'static str {
    #[cfg(target_arch = "x86_64")]
    return "x64";
    #[cfg(target_arch = "x86")]
    return "ia32";
    #[cfg(target_arch = "aarch64")]
    return "arm64";
    #[cfg(target_arch = "arm")]
    return "arm";
    #[cfg(target_arch = "powerpc64")]
    return "ppc64";
    #[cfg(target_arch = "s390x")]
    return "s390x";
    #[cfg(target_arch = "riscv64")]
    return "riscv64";
    #[cfg(target_arch = "loongarch64")]
    return "loong64";
    #[allow(unreachable_code)]
    "unknown"
}

/// Returns the operating-system machine type.
///
/// POSIX targets use `uname`; non-POSIX targets use the Rust target
/// architecture with Node-compatible names where they differ.
///
/// # Examples
///
/// `machine_type()` commonly returns values such as `x86_64` or `arm64`.
///
/// # Errors
///
/// Returns an operating-system error if the POSIX `uname` query fails.
///
/// # Panics
///
/// This function does not panic.
pub fn machine_type() -> std::io::Result<String> {
    #[cfg(unix)]
    {
        let system = system_uname()?;
        Ok(uname_field(&system.machine))
    }
    #[cfg(not(unix))]
    {
        let machine = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            "x86" => "i686",
            architecture => architecture,
        };
        Ok(machine.to_owned())
    }
}

/// Returns the host name of the operating system.
///
/// POSIX targets use the `nodename` from `uname`; Windows uses `COMPUTERNAME`.
///
/// # Examples
///
/// `host_name()` returns the system's configured host name.
///
/// # Errors
///
/// Returns an operating-system error if the host name cannot be queried.
///
/// # Panics
///
/// This function does not panic.
pub fn host_name() -> std::io::Result<String> {
    #[cfg(unix)]
    {
        let system = system_uname()?;
        Ok(uname_field(&system.nodename))
    }
    #[cfg(windows)]
    {
        std::env::var_os("COMPUTERNAME")
            .filter(|value| !value.is_empty())
            .map(|value| value.to_string_lossy().into_owned())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "COMPUTERNAME is unavailable")
            })
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "host name lookup is unsupported on this target",
        ))
    }
}

/// Returns the operating-system name used by Node's `os.type()`.
///
/// POSIX targets use the `sysname` from `uname`; Windows returns `Windows_NT`.
///
/// # Examples
///
/// `system_type()` returns values such as `Linux`, `Darwin`, or `Windows_NT`.
///
/// # Errors
///
/// Returns an operating-system error if the POSIX `uname` query fails.
///
/// # Panics
///
/// This function does not panic.
pub fn system_type() -> std::io::Result<String> {
    #[cfg(unix)]
    {
        let system = system_uname()?;
        Ok(uname_field(&system.sysname))
    }
    #[cfg(windows)]
    {
        Ok("Windows_NT".to_owned())
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "operating system type lookup is unsupported on this target",
        ))
    }
}

/// Returns the operating-system release string.
///
/// POSIX targets use the `release` field from `uname`; Windows uses the
/// reported major, minor, and build version.
///
/// # Examples
///
/// `system_release()` returns a string such as `6.8.0-...` or `10.0.26100`.
///
/// # Errors
///
/// Returns an operating-system error if the version cannot be queried.
///
/// # Panics
///
/// This function does not panic.
pub fn system_release() -> std::io::Result<String> {
    #[cfg(unix)]
    {
        let system = system_uname()?;
        Ok(uname_field(&system.release))
    }
    #[cfg(windows)]
    {
        let version = windows_version_info()?;
        Ok(format!(
            "{}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        ))
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "operating system release lookup is unsupported on this target",
        ))
    }
}

/// Returns the operating-system version string.
///
/// POSIX targets use the `version` field from `uname`; Windows returns the
/// Windows version and build reported by the operating system.
///
/// # Examples
///
/// `system_version()` returns the system version text, such as a kernel build
/// description on Linux.
///
/// # Errors
///
/// Returns an operating-system error if the version cannot be queried.
///
/// # Panics
///
/// This function does not panic.
pub fn system_version() -> std::io::Result<String> {
    #[cfg(unix)]
    {
        let system = system_uname()?;
        Ok(uname_field(&system.version))
    }
    #[cfg(windows)]
    {
        let version = windows_version_info()?;
        Ok(format!(
            "Windows {}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        ))
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "operating system version lookup is unsupported on this target",
        ))
    }
}

#[cfg(windows)]
fn windows_version_info()
-> std::io::Result<windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW> {
    use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        dwMajorVersion: 0,
        dwMinorVersion: 0,
        dwBuildNumber: 0,
        dwPlatformId: 0,
        szCSDVersion: [0; 128],
    };
    // SAFETY: `version` is initialized with its required size and remains
    // writable for the duration of the Win32 call.
    let status = unsafe { RtlGetVersion(&mut version) };
    if status != 0 {
        return Err(std::io::Error::from_raw_os_error(status));
    }
    Ok(version)
}

#[cfg(unix)]
fn system_uname() -> std::io::Result<libc::utsname> {
    let mut system = std::mem::MaybeUninit::<libc::utsname>::uninit();
    // SAFETY: `uname` initializes the provided structure on success, and the
    // pointer remains valid for the duration of the call.
    if unsafe { libc::uname(system.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the successful `uname` call initialized every field.
    Ok(unsafe { system.assume_init() })
}

#[cfg(unix)]
fn uname_field(value: &[libc::c_char]) -> String {
    // SAFETY: POSIX defines `utsname` string fields as NUL-terminated.
    unsafe { CStr::from_ptr(value.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

/// Returns the target byte order as `LE` or `BE`.
///
/// # Examples
///
/// `endianness()` reports the byte order used by native integer encoding.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub const fn endianness() -> &'static str {
    if cfg!(target_endian = "little") {
        "LE"
    } else {
        "BE"
    }
}

/// Returns the platform-specific end-of-line marker.
///
/// # Examples
///
/// `end_of_line()` returns `\n` on POSIX and `\r\n` on Windows.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub const fn end_of_line() -> &'static str {
    if cfg!(windows) { "\r\n" } else { "\n" }
}

/// Returns the platform-specific path to the null device.
///
/// # Examples
///
/// `null_device()` returns `/dev/null` on POSIX and `\\.\nul` on Windows.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub const fn null_device() -> &'static str {
    if cfg!(windows) {
        "\\\\.\\nul"
    } else {
        "/dev/null"
    }
}

/// Returns the platform temporary directory without trailing separators.
///
/// On Windows, `TEMP` takes precedence over `TMP`. On other targets,
/// `TMPDIR`, `TMP`, and `TEMP` are checked in that order before using the
/// standard-library fallback.
///
/// # Examples
///
/// `temporary_directory()` returns the first nonempty configured temporary path.
///
/// # Errors
///
/// This function has no error condition.
///
/// # Panics
///
/// This function does not panic.
pub fn temporary_directory() -> PathBuf {
    #[cfg(windows)]
    let candidates = ["TEMP", "TMP"];
    #[cfg(not(windows))]
    let candidates = ["TMPDIR", "TMP", "TEMP"];
    let path = candidates
        .iter()
        .filter_map(std::env::var_os)
        .find(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    if path.is_absolute() && path.parent().is_none() {
        return path;
    }
    let value = path.to_string_lossy();
    #[cfg(windows)]
    let value = value.trim_end_matches(['\\', '/']);
    #[cfg(not(windows))]
    let value = value.trim_end_matches('/');
    if value.is_empty() {
        path
    } else {
        PathBuf::from(value)
    }
}

/// Returns the current user's home directory when it can be determined.
///
/// # Examples
///
/// `home_directory()` checks `HOME`/`USERPROFILE` first, then uses the user
/// database on POSIX or `HOMEDRIVE`/`HOMEPATH` on Windows.
///
/// # Errors
///
/// This function has no error condition; an unset variable returns `None`.
///
/// # Panics
///
/// This function does not panic.
pub fn home_directory() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
            return Some(PathBuf::from(home));
        }
        home_directory_from_user_database()
    }
    #[cfg(windows)]
    {
        if let Some(home) = std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()) {
            return Some(PathBuf::from(home));
        }
        let drive = std::env::var_os("HOMEDRIVE")?;
        let path = std::env::var_os("HOMEPATH")?;
        if drive.is_empty() || path.is_empty() {
            return None;
        }
        let mut home = drive;
        home.push(path);
        Some(PathBuf::from(home))
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

/// Information about the current operating-system user.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UserInfo {
    /// Effective user identifier, or `-1` on Windows.
    pub uid: i64,
    /// Effective group identifier, or `-1` on Windows.
    pub gid: i64,
    /// Account name.
    pub username: String,
    /// Account home directory.
    pub home_directory: PathBuf,
    /// Login shell, when the platform provides one.
    pub shell: Option<String>,
}

/// Returns information about the current effective user.
///
/// POSIX targets use the effective user's password database record. Windows
/// uses the current account environment and reports `-1` for uid and gid.
///
/// # Examples
///
/// `user_info()` returns the account name and home directory.
///
/// # Errors
///
/// Returns an operating-system error if the account name or home directory
/// cannot be determined.
///
/// # Panics
///
/// This function does not panic.
pub fn user_info() -> std::io::Result<UserInfo> {
    #[cfg(unix)]
    {
        let (_buffer, entry) = passwd_entry().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "could not find the effective user in the password database",
            )
        })?;
        let username = passwd_string(entry.pw_name).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "effective user has no account name",
            )
        })?;
        let home_directory = passwd_path(entry.pw_dir).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "effective user has no home directory",
            )
        })?;
        let shell = passwd_string(entry.pw_shell);
        Ok(UserInfo {
            uid: entry.pw_uid as i64,
            gid: entry.pw_gid as i64,
            username,
            home_directory,
            shell,
        })
    }
    #[cfg(windows)]
    {
        let username = std::env::var_os("USERNAME")
            .filter(|value| !value.is_empty())
            .map(|value| value.to_string_lossy().into_owned())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "USERNAME is unavailable")
            })?;
        let home_directory = home_directory().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "user home directory is unavailable",
            )
        })?;
        Ok(UserInfo {
            uid: -1,
            gid: -1,
            username,
            home_directory,
            shell: None,
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "user information lookup is unsupported on this target",
        ))
    }
}

#[cfg(unix)]
fn home_directory_from_user_database() -> Option<PathBuf> {
    let (_buffer, entry) = passwd_entry()?;
    passwd_path(entry.pw_dir)
}

#[cfg(unix)]
fn passwd_entry() -> Option<(Vec<u8>, libc::passwd)> {
    let mut buffer_size = 1024_usize;
    loop {
        let mut buffer = vec![0_u8; buffer_size];
        let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
        let mut result = std::ptr::null_mut();
        // SAFETY: the passwd storage and byte buffer stay writable and alive
        // for the call; libc receives the buffer's exact capacity.
        let status = unsafe {
            libc::getpwuid_r(
                libc::geteuid(),
                entry.as_mut_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut result,
            )
        };
        if status == libc::ERANGE {
            buffer_size = buffer_size.checked_mul(2)?;
            if buffer_size > 1_048_576 {
                return None;
            }
            continue;
        }
        if status != 0 || result.is_null() {
            return None;
        }
        // SAFETY: a non-null result means libc initialized the passwd record.
        let entry = unsafe { entry.assume_init() };
        return Some((buffer, entry));
    }
}

#[cfg(unix)]
fn passwd_string(value: *const libc::c_char) -> Option<String> {
    if value.is_null() {
        return None;
    }
    // SAFETY: password database string fields are NUL-terminated and stay
    // valid while the backing buffer returned by `passwd_entry` is alive.
    Some(
        unsafe { CStr::from_ptr(value) }
            .to_string_lossy()
            .into_owned(),
    )
}

#[cfg(unix)]
fn passwd_path(value: *const libc::c_char) -> Option<PathBuf> {
    if value.is_null() {
        return None;
    }
    // SAFETY: password database string fields are NUL-terminated and stay
    // valid while the backing buffer returned by `passwd_entry` is alive.
    let value = unsafe { CStr::from_ptr(value) };
    Some(PathBuf::from(OsStr::from_bytes(value.to_bytes())))
}

/// Returns the number of logical CPUs available to the current process.
///
/// # Examples
///
/// `available_parallelism()` reports the process-visible CPU concurrency.
///
/// # Errors
///
/// Returns an operating-system error when the value cannot be determined.
///
/// # Panics
///
/// This function does not panic.
pub fn available_parallelism() -> std::io::Result<usize> {
    std::thread::available_parallelism().map(usize::from)
}

/// Returns the one-, five-, and fifteen-minute system load averages.
///
/// POSIX targets query the operating system. Other targets return zero values,
/// matching Node.js on Windows.
///
/// # Examples
///
/// `load_average()` always returns three values in one-, five-, fifteen-minute order.
///
/// # Errors
///
/// This function has no error condition; unsupported or failed queries return zeros.
///
/// # Panics
///
/// This function does not panic.
pub fn load_average() -> [f64; 3] {
    #[cfg(unix)]
    {
        let mut averages = [0.0; 3];
        // SAFETY: `averages` is a writable array of three doubles and the
        // matching element count bounds the operating-system write.
        let written = unsafe { libc::getloadavg(averages.as_mut_ptr(), 3) };
        if written < 0 {
            return [0.0; 3];
        }
        averages
    }
    #[cfg(not(unix))]
    {
        [0.0; 3]
    }
}

/// Returns the amount of free system memory in bytes.
///
/// Supported Unix and Windows targets query the host operating system. Targets
/// without system-memory support return zero.
///
/// # Examples
///
/// `free_memory()` returns the currently free RAM size in bytes.
///
/// # Errors
///
/// This function has no error condition; unavailable readings return zero.
///
/// # Panics
///
/// This function does not panic.
pub fn free_memory() -> u64 {
    memory_snapshot().0
}

/// Returns the total amount of system memory in bytes.
///
/// Supported Unix and Windows targets query the host operating system. Targets
/// without system-memory support return zero.
///
/// # Examples
///
/// `total_memory()` returns the installed RAM size in bytes.
///
/// # Errors
///
/// This function has no error condition; unavailable readings return zero.
///
/// # Panics
///
/// This function does not panic.
pub fn total_memory() -> u64 {
    memory_snapshot().1
}

/// Returns the system uptime in whole seconds.
///
/// Supported Unix and Windows targets query the host operating system. Targets
/// without system-uptime support return zero.
///
/// # Examples
///
/// `system_uptime()` returns elapsed seconds since the operating system booted.
///
/// # Errors
///
/// This function has no error condition; unavailable readings return zero.
///
/// # Panics
///
/// This function does not panic.
pub fn system_uptime() -> u64 {
    #[cfg(any(unix, windows))]
    {
        sysinfo::System::uptime().unwrap_or(0)
    }
    #[cfg(not(any(unix, windows)))]
    {
        0
    }
}

#[cfg(any(unix, windows))]
fn memory_snapshot() -> (u64, u64) {
    use sysinfo::{MemoryRefreshKind, System};

    let Ok(mut system) = System::new() else {
        return (0, 0);
    };
    system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    (system.free_memory(), system.total_memory())
}

#[cfg(not(any(unix, windows)))]
fn memory_snapshot() -> (u64, u64) {
    (0, 0)
}
