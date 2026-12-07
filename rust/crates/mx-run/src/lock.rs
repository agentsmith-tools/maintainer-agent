//! The run lock: descriptor 9, open on `STATE_DIR/run.lock`, and the host slot: descriptor 8,
//! open on one of the slot files under the runtime directory (magent#361).
//!
//! Every task of a profile shares one working tree, so two runs at once would
//! fight over `HEAD`. The bash does `exec 9>"$STATE_DIR/run.lock"` and then
//! `flock -w "$LOCK_WAIT" 9`. Two properties matter and both are kept:
//!
//! - The descriptor is number 9 and stays inheritable. The agent and whatever it
//!   starts inherit it, so they hold the lock after `run.sh` itself is gone, and
//!   `install.sh` and the helper's `_lock_held` ask the file whether the lock is
//!   taken. A Rust `File` is opened close-on-exec, so [`open_run_lock`] opens
//!   the file, makes a descriptor numbered 9 and duplicates the file onto it,
//!   which leaves the copy without the close-on-exec flag.
//! - The file is created when missing and truncated, as `>` does.
//!
//! No `unsafe` is needed. A descriptor is reached by opening `/dev/null` until the kernel hands
//! out its number, which the lowest-free-descriptor rule guarantees when it is free, and which
//! fails the call when it is taken by something this process did not open. The bash replaces
//! whatever sits there; here the run refuses (decision `P2A-fd9`, and `P361-fd8` for the slot),
//! because closing a descriptor the program does not own needs `unsafe`. Descriptor 9 has a
//! second way out, a restart with it closed ([`crate::reexec`]), because a caller that holds
//! it exists (the hook lock); nothing the suite knows holds descriptor 8.

use rustix::io::dup2;
use std::fs::{File, OpenOptions};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;

/// The descriptor the lock lives on.
pub const LOCK_FD: i32 = 9;

/// The descriptor the host slot lives on.
pub const SLOT_FD: i32 = 8;

/// Why a lock file could not be opened on its descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockOpenError {
    /// `open` failed. The text is the system's, such as `Is a directory`.
    Open(String),
    /// The descriptor is already in use by something this process did not open.
    FdTaken(i32),
    /// Duplicating the file onto the descriptor failed.
    Dup(String),
}

impl std::fmt::Display for LockOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open(reason) | Self::Dup(reason) => f.write_str(reason),
            Self::FdTaken(fd) => {
                write!(f, "file descriptor {fd} is already open in this process")
            }
        }
    }
}

/// An error as the C library words it: Rust adds ` (os error N)`.
#[must_use]
pub fn os_text(error: &std::io::Error) -> String {
    let text = error.to_string();
    match text.rfind(" (os error ") {
        Some(at) => text[..at].to_string(),
        None => text,
    }
}

/// A lock file, open on its descriptor until this value drops: the run lock on 9, or the host
/// slot on 8.
#[derive(Debug)]
pub struct RunLock {
    fd: OwnedFd,
}

impl RunLock {
    /// A lock on whatever descriptor the file has. For tests and callers that
    /// cannot claim descriptor 9 or 8; the program itself uses [`open_run_lock`] and
    /// [`open_host_slot`].
    #[must_use]
    pub fn from_file(file: File) -> Self {
        Self { fd: OwnedFd::from(file) }
    }

    /// The descriptor number: [`LOCK_FD`] for a lock made by [`open_run_lock`], [`SLOT_FD`] for
    /// a slot made by [`open_host_slot`].
    #[must_use]
    pub fn raw_fd(&self) -> i32 {
        self.fd.as_raw_fd()
    }
}

/// `exec 9>"$path"`.
pub fn open_run_lock(path: &Path) -> Result<RunLock, LockOpenError> {
    open_on(LOCK_FD, path)
}

/// `exec 8>"$path"`: the host slot. A caller that already holds a slot drops it first, because
/// the descriptor is the slot: the bash replaces it, and a still-open 8 reads as taken here.
pub fn open_host_slot(path: &Path) -> Result<RunLock, LockOpenError> {
    open_on(SLOT_FD, path)
}

/// Opens `path` as `>` does and places the descriptor on number `fd`.
fn open_on(fd: i32, path: &Path) -> Result<RunLock, LockOpenError> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|error| LockOpenError::Open(os_text(&error)))?;
    let mut target = claim_descriptor(fd)?;
    dup2(&file, &mut target).map_err(|error| LockOpenError::Dup(error.to_string()))?;
    Ok(RunLock { fd: target })
}

/// An owned descriptor numbered `fd`, or an error when `fd` is taken.
fn claim_descriptor(fd: i32) -> Result<OwnedFd, LockOpenError> {
    let mut below: Vec<File> = Vec::new();
    loop {
        let probe =
            File::open("/dev/null").map_err(|error| LockOpenError::Open(os_text(&error)))?;
        let number = probe.as_raw_fd();
        if number == fd {
            return Ok(OwnedFd::from(probe));
        }
        if number > fd {
            return Err(LockOpenError::FdTaken(fd));
        }
        below.push(probe);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_os_error_text_loses_rusts_suffix() {
        let error = std::fs::File::open("/nonexistent/x").unwrap_err();
        assert_eq!(os_text(&error), "No such file or directory");
    }

    #[test]
    fn a_directory_cannot_be_the_lock_file() {
        let dir = std::env::temp_dir();
        match open_run_lock(&dir) {
            Err(LockOpenError::Open(reason)) => assert_eq!(reason, "Is a directory"),
            other => panic!("expected an open failure, got {other:?}"),
        }
    }
}
