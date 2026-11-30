//! Process startup helpers and background command construction.
//! Callers retain control of environment, stdio, and process lifetime. Interactive,
//! detached, and private-desktop launches must select their own console policy.

use std::ffi::OsStr;
use std::ffi::OsString;
use std::process::Command;

/// Read the original invocation, including when a Linux musl test constructor
/// runs before Rust has initialized its argument iterator.
pub fn startup_args_os() -> impl Iterator<Item = OsString> {
    #[cfg(all(target_os = "linux", target_env = "musl"))]
    {
        linux_args_or_procfs(std::env::args_os()).into_iter()
    }
    #[cfg(not(all(target_os = "linux", target_env = "musl")))]
    std::env::args_os()
}

/// Use the supplied Linux argument list when available. Early process setup
/// may call this on any Linux libc before the standard runtime starts.
#[cfg(target_os = "linux")]
pub fn linux_args_or_procfs(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let args: Vec<_> = args.into_iter().collect();
    if !args.is_empty() {
        return args;
    }
    let Ok(bytes) = std::fs::read("/proc/self/cmdline") else {
        return args;
    };
    decode_procfs_args(&bytes)
}

#[cfg(target_os = "linux")]
fn decode_procfs_args(bytes: &[u8]) -> Vec<OsString> {
    use std::os::unix::ffi::OsStringExt;

    let Some(bytes) = bytes.strip_suffix(&[0]) else {
        return Vec::new();
    };
    bytes
        .split(|byte| *byte == 0)
        .map(|arg| OsString::from_vec(arg.to_vec()))
        .collect()
}

/// Construct a background command, suppressing console allocation on Windows.
/// Convert with `tokio::process::Command::from` for asynchronous execution.
/// Subsequent Windows `creation_flags` calls must retain `CREATE_NO_WINDOW`.
pub fn background_command(program: impl AsRef<OsStr>) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        let mut command = Command::new(program);
        command.creation_flags(/*flags*/ 0x0800_0000); // CREATE_NO_WINDOW
        command
    }
    #[cfg(not(windows))]
    Command::new(program)
}

#[cfg(all(test, windows))]
#[path = "background_command_tests.rs"]
mod tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "startup_args_tests.rs"]
mod startup_args_tests;
