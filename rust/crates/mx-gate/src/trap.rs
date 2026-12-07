//! The exit trap of the gate: what the bash `EXIT` trap does when a signal ends the run (decision `PB-8`).
//!
//! The bash gate sets `trap _on_exit EXIT`. It removes every scratch directory the run made and, when the
//! run took the merge window and neither kept nor gave it back, gives it back. Bash runs that trap when
//! SIGHUP, SIGINT or SIGTERM ends the script, and when `timeout` ends the process group. A Rust program
//! runs no destructor on a fatal signal, so without this module a verify that `timeout`, systemd or a
//! Ctrl-C ended left its scratch tree (a source checkout and a cargo target, gigabytes under the state
//! directory) and a merge window that blocked every other actor until it expired.
//!
//! [`install`] starts a thread that waits for those signals. When one arrives the thread
//!
//! 1. kills the container run, forwards the signal to the process group of every other live child and
//!    waits for them to be reaped (five seconds, then `SIGKILL`); from that moment no call starts a child and every call holds before it answers, so
//!    the main thread prints no verdict about a child the forward killed;
//! 2. removes every armed scratch path and the directories the sandbox made for itself;
//! 3. gives the merge window back when a [`WindowGuard`](crate::engine) holds one, through the release
//!    that `app` registered with [`set_window_release`], which runs on a [`RealProc`](mx_ports::RealProc)
//!    made for cleanup (the only adapter that still starts a program at that point);
//! 4. dies of the signal, so the caller sees the status a shell reports (128 + n).
//!
//! The normal paths arm and disarm through [`Armed`] and [`WindowHeld`], which only record; the files and
//! the window are given back by the code that owns them, as before. A signal that the caller left ignored
//! when the program started stays ignored, because bash does not trap what it inherited as ignored.

use signal_hook::consts::signal::{SIGALRM, SIGHUP, SIGINT, SIGKILL, SIGTERM, SIGUSR1, SIGUSR2};
use signal_hook::iterator::Signals;
use signal_hook::low_level::emulate_default_handler;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The signals the bash `EXIT` trap runs for when they kill the script and that a caller can send.
const FATAL: [i32; 6] = [SIGHUP, SIGINT, SIGTERM, SIGUSR1, SIGUSR2, SIGALRM];
/// The signals forwarded to the children; the others name the shell alone, as in bash.
const FORWARDED: [i32; 3] = [SIGHUP, SIGINT, SIGTERM];
/// How long the children get to die before they receive `SIGKILL`.
const CHILD_GRACE: Duration = Duration::from_secs(5);
/// How long a call holds once the program is ending: longer than the thread waits for the children.
const HOLD: Duration = Duration::from_secs(20);

type Release = Arc<dyn Fn() + Send + Sync>;

/// What a signal has to undo: the armed paths, the window release, the count of windows held.
#[derive(Default)]
struct Registry {
    paths: Mutex<Vec<PathBuf>>,
    release: Mutex<Option<Release>>,
    /// Removes the directories the sandbox made for itself.
    sandbox_scratch: Mutex<Option<Release>>,
    /// How many guards hold a window they took and have not settled.
    held: AtomicUsize,
}

/// The registry of this process. The unit tests of the registry use one of their own, so the gate's
/// own tests, which take windows and make scratch directories in parallel, cannot disturb them.
static GLOBAL: Registry = Registry {
    paths: Mutex::new(Vec::new()),
    release: Mutex::new(None),
    sandbox_scratch: Mutex::new(None),
    held: AtomicUsize::new(0),
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Registry {
    fn arm(&self, path: &Path) {
        lock(&self.paths).push(path.to_path_buf());
    }

    fn disarm(&self, path: &Path) {
        let mut paths = lock(&self.paths);
        if let Some(at) = paths.iter().position(|candidate| candidate == path) {
            paths.remove(at);
        }
    }

    /// Removes every armed path, then gives back a window that is held: the bash `_on_exit`.
    fn run(&self) {
        let paths: Vec<PathBuf> = std::mem::take(&mut *lock(&self.paths));
        for path in paths {
            if path.is_dir() {
                drop(std::fs::remove_dir_all(&path));
            } else {
                drop(std::fs::remove_file(&path));
            }
        }
        if let Some(remove) = lock(&self.sandbox_scratch).clone() {
            remove();
        }
        let release = lock(&self.release).clone();
        if self.held.load(Ordering::SeqCst) > 0
            && let Some(release) = release
        {
            release();
        }
    }
}

/// A path that a fatal signal removes. Dropping the guard disarms it and removes nothing.
#[derive(Debug)]
pub struct Armed {
    path: PathBuf,
}

impl Armed {
    /// Puts `path` under the guard: the bash `_scratch_dirs+=("$d")`.
    #[must_use]
    pub fn new(path: &Path) -> Self {
        GLOBAL.arm(path);
        Self { path: path.to_path_buf() }
    }
}

impl Drop for Armed {
    fn drop(&mut self) {
        GLOBAL.disarm(&self.path);
    }
}

/// A merge window this process took and has not settled: the bash `WINDOW_TOOK=1`. Dropping it settles.
pub struct WindowHeld {
    registry: &'static Registry,
    settled: bool,
}

impl WindowHeld {
    /// The window was taken.
    #[must_use]
    pub fn new() -> Self {
        Self::on(&GLOBAL)
    }

    fn on(registry: &'static Registry) -> Self {
        registry.held.fetch_add(1, Ordering::SeqCst);
        Self { registry, settled: false }
    }

    /// The window was given back, or kept on purpose.
    pub fn settle(&mut self) {
        if !self.settled {
            self.settled = true;
            self.registry.held.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl Default for WindowHeld {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WindowHeld {
    fn drop(&mut self) {
        self.settle();
    }
}

/// What gives the window back when a signal ends the run. `app` sets it once the helper is known.
pub fn set_window_release(release: impl Fn() + Send + Sync + 'static) {
    *lock(&GLOBAL.release) = Some(Arc::new(release));
}

/// What removes the directories the sandbox made for itself when a signal ends the run.
pub fn set_sandbox_scratch_removal(remove: impl Fn() + Send + Sync + 'static) {
    *lock(&GLOBAL.sandbox_scratch) = Some(Arc::new(remove));
}

/// Removes every armed path now, then gives back a window that is held: the bash `_on_exit`.
pub fn run_now() {
    GLOBAL.run();
}

/// The signals this process had ignored when it started, from `SigIgn` in `/proc/self/status`.
fn ignored_at_start() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("SigIgn:"))
                .and_then(|hex| u64::from_str_radix(hex.trim(), 16).ok())
        })
        .unwrap_or(0)
}

/// Forwards `signal` to the live children and waits for them to be reaped, with `SIGKILL` after the grace.
fn stop_children(signal: i32) {
    if !FORWARDED.contains(&signal) {
        return;
    }
    mx_ports::refuse_new_children(HOLD);
    // The container run of a verify is a pipeline stage: it has its own set, and a program that ends
    // on a signal ends it too, or the run would outlive the gate that started it.
    let _ = mx_ports::kill_live_pipelines();
    let _ = mx_ports::forward_signal_to_children(signal);
    let gone = |limit: Duration| {
        let end = Instant::now() + limit;
        while mx_ports::live_children() > 0 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        mx_ports::live_children() == 0
    };
    if !gone(CHILD_GRACE) {
        let _ = mx_ports::forward_signal_to_children(SIGKILL);
        let _ = gone(Duration::from_secs(2));
    }
}

/// Starts the thread that handles fatal signals. Call it once, at the start of `main`.
pub fn install() {
    let ignored = ignored_at_start();
    let wanted: Vec<i32> = FATAL
        .iter()
        .copied()
        .filter(|signal| {
            u32::try_from(*signal - 1).ok().is_none_or(|bit| ignored & (1_u64 << bit) == 0)
        })
        .collect();
    let Ok(mut signals) = Signals::new(wanted) else {
        return;
    };
    drop(std::thread::spawn(move || {
        // The first signal ends the program, so this waits for one value.
        if let Some(signal) = signals.forever().next() {
            stop_children(signal);
            run_now();
            // The default action of the signal: the process ends by it, as the bash ends after its trap.
            drop(emulate_default_handler(signal));
            std::process::exit(128 + signal);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mx-gate-trap-{tag}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(dir.join("r")).expect("the directory can be made");
        std::fs::write(dir.join("r/file"), "x").expect("the file can be written");
        dir
    }

    #[test]
    fn run_removes_an_armed_directory_and_an_armed_file() {
        let registry = Registry::default();
        let base = dir("armed");
        registry.arm(&base.join("r"));
        registry.arm(&base.join("r/file"));
        registry.run();
        assert!(!base.join("r").exists(), "the directory was not removed");
        drop(std::fs::remove_dir_all(&base));
    }

    #[test]
    fn a_disarmed_path_is_not_removed() {
        let registry = Registry::default();
        let base = dir("disarm");
        registry.arm(&base);
        registry.disarm(&base);
        registry.run();
        assert!(base.exists(), "a disarmed directory was removed by a signal");
        drop(std::fs::remove_dir_all(&base));
    }

    #[test]
    fn the_guard_arms_the_process_registry_and_dropping_it_disarms_without_removing() {
        let base = dir("guard");
        let guard = Armed::new(&base);
        assert!(lock(&GLOBAL.paths).contains(&base), "the guard armed nothing");
        drop(guard);
        assert!(!lock(&GLOBAL.paths).contains(&base), "the guard did not disarm");
        assert!(base.exists(), "dropping the guard removed the directory");
        drop(std::fs::remove_dir_all(&base));
    }

    fn counting(registry: &Registry) -> Arc<AtomicUsize> {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&calls);
        *lock(&registry.release) = Some(Arc::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }));
        calls
    }

    #[test]
    fn a_window_that_is_held_is_given_back_and_one_that_is_settled_is_not() {
        let registry = Registry::default();
        let calls = counting(&registry);
        registry.run();
        assert_eq!(calls.load(Ordering::SeqCst), 0, "the release ran with no window held");
        registry.held.fetch_add(1, Ordering::SeqCst);
        registry.run();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "a held window was not given back");
        registry.held.fetch_sub(1, Ordering::SeqCst);
        registry.run();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "a settled window was given back again");
    }

    #[test]
    fn a_window_with_no_release_registered_is_left_alone_and_run_does_not_panic() {
        let registry = Registry::default();
        registry.held.fetch_add(1, Ordering::SeqCst);
        registry.run();
    }

    #[test]
    fn a_window_guard_counts_once_per_take_and_a_second_settle_subtracts_nothing() {
        let registry: &'static Registry = Box::leak(Box::default());
        let mut first = WindowHeld::on(registry);
        let second = WindowHeld::on(registry);
        assert_eq!(registry.held.load(Ordering::SeqCst), 2);
        first.settle();
        first.settle();
        assert_eq!(registry.held.load(Ordering::SeqCst), 1, "a second settle subtracted again");
        drop(second);
        assert_eq!(registry.held.load(Ordering::SeqCst), 0, "dropping did not settle");
        drop(first);
        assert_eq!(registry.held.load(Ordering::SeqCst), 0);
    }
}
