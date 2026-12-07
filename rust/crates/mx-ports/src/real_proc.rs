use crate::{Proc, ProcError, ProcExit, ProcOutput, ProcSpec, lock};
use std::ffi::{OsStr, OsString};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// How long the readers get to reach end of file after the kill.
pub(crate) const KILL_GRACE: Duration = Duration::from_millis(500);
/// Where the `kill` utility lives, in the order tried.
pub(crate) const KILL_TOOLS: [&str; 2] = ["/bin/kill", "/usr/bin/kill"];
/// Reported when a status carries neither an exit code nor a signal.
const UNKNOWN_EXIT: i32 = 255;

/// The children [`RealProc`] has started and not yet reaped, process-wide.
#[derive(Debug, Default)]
struct Live {
    pids: Vec<u32>,
    /// Set when the program is ending on a signal: how long a call holds before it answers.
    stopping: Option<Duration>,
}

static LIVE: Mutex<Live> = Mutex::new(Live { pids: Vec::new(), stopping: None });

/// Takes a child out of the live set when the call that started it returns.
struct Registered(u32);

impl Drop for Registered {
    fn drop(&mut self) {
        lock(&LIVE).pids.retain(|pid| *pid != self.0);
    }
}

/// How many children started by a [`RealProc`] have not been reaped.
#[must_use]
pub fn live_children() -> usize {
    lock(&LIVE).pids.len()
}

/// Sends `signal` (a number) to the process group of every live child and returns how many groups
/// the `kill` utility reached.
///
/// A terminal's Ctrl-C reaches a shell's children because the shell leaves them in its own group.
/// Every child here leads a group of its own, so the signal handler of a program that runs children
/// forwards the signal with this and then waits for [`live_children`] to reach zero. The lock is
/// held while it signals, so a spawn that is under way registers before this looks.
pub fn forward_signal_to_children(signal: i32) -> usize {
    let tools: Vec<PathBuf> = KILL_TOOLS.iter().map(PathBuf::from).collect();
    let name = signal.to_string();
    lock(&LIVE).pids.iter().filter(|pid| signal_group(&tools, **pid, &name) == Ok(true)).count()
}

/// Marks the program as ending on a signal. A [`RealProc`] call that starts after this is refused
/// with [`ProcError::Spawn`], and every call, refused or finished, holds for `hold` before it answers.
/// The hold keeps the program from printing a verdict about a child that the forward killed, in the
/// moments before the signal handler ends the process. Pass a hold longer than the handler waits.
pub fn refuse_new_children(hold: Duration) {
    lock(&LIVE).stopping = Some(hold);
}

/// Holds for the time [`refuse_new_children`] set, when it was called: what every call that ends while the
/// program is stopping does before it answers. [`RealPipe`](crate::RealPipe) uses it for a pipeline.
pub(crate) fn hold_while_stopping() {
    let hold = lock(&LIVE).stopping;
    if let Some(hold) = hold {
        thread::sleep(hold);
    }
}

/// Runs programs for real.
///
/// - The program is an argument vector. No shell reads it.
/// - The program name is resolved against the adapter's own search path:
///   relative and empty entries are skipped, and a name with a slash must be
///   an absolute path.
/// - The child starts with an empty environment. It gets the variables the
///   adapter was built with, then the call's own, then `PATH` (the search
///   path) and `LC_ALL`, which a call cannot override through `env`. `LC_ALL` is
///   `C` unless the call sets [`ProcSpec::locale`] to a plain locale name.
/// - The child leads its own process group. When the timeout expires the
///   whole group gets `SIGKILL`, so `sh -c 'sleep 30 &'` leaves nothing behind.
/// - A child that dies of signal `n` reports exit code `128 + n`.
/// - Standard output and standard error are captured separately.
///
/// The process-group kill runs the `kill` utility. Rust's standard library has
/// no safe call for it, and this workspace forbids `unsafe`. If the utility is
/// missing, a timed-out call returns [`ProcError::KillFailed`] after killing
/// the program itself.
///
/// A program that exits but leaves a child holding its output pipes open still
/// counts as running until the timeout: the call waits for the pipes to close.
#[derive(Debug, Clone)]
pub struct RealProc {
    search_dirs: Vec<PathBuf>,
    base_env: Vec<(String, String)>,
    kill_tools: Vec<PathBuf>,
    /// Set by [`RealProc::for_cleanup`]: the adapter of the signal handler's own calls.
    cleanup: bool,
}

impl RealProc {
    /// An adapter that resolves programs against `search_path` and passes
    /// `base_env` to every child.
    pub fn new(search_path: impl Into<OsString>, base_env: Vec<(String, String)>) -> Self {
        Self {
            search_dirs: absolute_entries(&search_path.into()),
            base_env,
            kill_tools: KILL_TOOLS.iter().map(PathBuf::from).collect(),
            cleanup: false,
        }
    }

    /// An adapter whose base environment is the variables named in `allow` that
    /// the current process has. A name the process lacks, or whose value is not
    /// UTF-8, is left out. This is the one place that reads the environment.
    pub fn from_process_env(search_path: impl Into<OsString>, allow: &[&str]) -> Self {
        let base_env = allow
            .iter()
            .filter_map(|name| std::env::var(name).ok().map(|value| ((*name).to_string(), value)))
            .collect();
        Self::new(search_path, base_env)
    }

    /// The adapter that a signal handler's cleanup uses: after [`refuse_new_children`] it still starts
    /// and answers at once, where every other adapter refuses and holds. The cleanup of a program that
    /// is ending on a signal may have to run one program (the call that gives back a lease), and it
    /// must do so while the rest of the program is held. It is for that call only: a program that
    /// asks it for anything else defeats the hold.
    #[must_use]
    pub fn for_cleanup(mut self) -> Self {
        self.cleanup = true;
        self
    }

    /// Uses `tool` instead of the system `kill` for the process-group kill.
    #[must_use]
    pub fn with_group_kill_tool(mut self, tool: impl Into<PathBuf>) -> Self {
        self.kill_tools = vec![tool.into()];
        self
    }
}

impl Proc for RealProc {
    fn run(&self, spec: &ProcSpec) -> Result<ProcOutput, ProcError> {
        let answer = self.run_call(spec);
        let hold = lock(&LIVE).stopping.filter(|_| !self.cleanup);
        if let Some(hold) = hold {
            thread::sleep(hold);
        }
        answer
    }
}

impl RealProc {
    fn run_call(&self, spec: &ProcSpec) -> Result<ProcOutput, ProcError> {
        let name = spec.argv.first();
        let program = resolve(&self.search_dirs, name)?;

        let launch = launch(&self.search_dirs, &program, name)?;
        let mut command = new_command(&launch.program);
        command
            .arg0(&launch.arg0)
            .args(&launch.leading)
            .args(&spec.argv.as_slice()[1..])
            .env_clear();
        for (key, value) in self.base_env.iter().chain(&spec.env) {
            command.env(key, value);
        }
        command
            .env("PATH", std::env::join_paths(&self.search_dirs).unwrap_or_default())
            .env("LC_ALL", locale_of(spec));
        if let Some(dir) = &spec.cwd {
            command.current_dir(dir);
        }
        command
            .process_group(0)
            .stdin(if spec.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let deadline = Deadline::after(spec.timeout);
        let (mut child, _registered) = {
            let mut live = lock(&LIVE);
            if live.stopping.is_some() && !self.cleanup {
                return Err(ProcError::Spawn {
                    program: name.clone(),
                    reason: "the program is ending on a signal".to_string(),
                });
            }
            let child = command.spawn().map_err(|error| ProcError::Spawn {
                program: name.clone(),
                reason: error.to_string(),
            })?;
            live.pids.push(child.id());
            let id = child.id();
            (child, Registered(id))
        };
        let pid = child.id();
        let io_error =
            |reason: &str| ProcError::Io { program: name.clone(), reason: reason.to_string() };

        if let (Some(bytes), Some(mut pipe)) = (&spec.stdin, child.stdin.take()) {
            let bytes = bytes.clone();
            // A child that never reads its input closes the pipe on exit and
            // the write fails. That is the child's answer, not an error here.
            drop(thread::spawn(move || drop(pipe.write_all(&bytes))));
        }
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io_error("the output pipes were not created"));
        };
        let out = Capture::start(stdout);
        let err = Capture::start(stderr);

        let mut status: Option<ExitStatus> = None;
        let mut wait_failure: Option<std::io::Error> = None;
        let exited = wait_until(deadline, || match child.try_wait() {
            Ok(Some(done)) => {
                status = Some(done);
                true
            }
            Ok(None) => false,
            Err(error) => {
                wait_failure = Some(error);
                true
            }
        });
        if let Some(error) = wait_failure {
            let _ = kill_group(&self.kill_tools, pid);
            let _ = child.kill();
            let _ = child.wait();
            return Err(io_error(&format!("waiting failed: {error}")));
        }
        let drained = exited && wait_until(deadline, || out.is_done() && err.is_done());

        if let (Some(done), true) = (status, drained) {
            let stdout =
                out.finish().map_err(|error| io_error(&format!("reading stdout: {error}")))?;
            let stderr =
                err.finish().map_err(|error| io_error(&format!("reading stderr: {error}")))?;
            return Ok(ProcOutput { exit: ProcExit::Code(exit_code(done)), stdout, stderr });
        }

        // The deadline passed. Kill the group, then the program itself in case
        // the group kill could not run, then reap it.
        let group = kill_group(&self.kill_tools, pid);
        let _ = child.kill();
        let _ = child.wait();
        wait_until(Deadline::after(KILL_GRACE), || out.is_done() && err.is_done());
        match group {
            Err(reason) => Err(ProcError::KillFailed { program: name.clone(), reason }),
            Ok(false) if status.is_none() => Err(ProcError::KillFailed {
                program: name.clone(),
                reason: "the kill utility reported failure while the program was still running"
                    .to_string(),
            }),
            Ok(_) => Ok(ProcOutput {
                exit: ProcExit::TimedOut,
                stdout: out.snapshot(),
                stderr: err.snapshot(),
            }),
        }
    }
}

/// The `LC_ALL` of a call: its locale when that is a plain name, else `C`.
fn locale_of(spec: &ProcSpec) -> &str {
    plain_locale(spec.locale.as_deref())
}

/// `name` when it is a plain locale name, else `C`.
pub(crate) fn plain_locale(name: Option<&str>) -> &str {
    match name {
        Some(name)
            if !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.@-".contains(&b)) =>
        {
            name
        }
        _ => "C",
    }
}

/// How many leading bytes of a file say whether it names an interpreter.
const SNIFF_BYTES: u64 = 128;

/// What `execve` is asked to run for a resolved program.
///
/// Decision P5B-1. The kernel answers ENOEXEC for a text file that names no
/// interpreter, and a shell answers that by running the file as a shell script. The
/// bash orchestrator started its helper, its tools and its stubs that way, so a
/// file that does not start with `#!` and holds no NUL byte in its first bytes runs
/// as `bash FILE ARGS`, with `bash` found on the adapter's search path. An empty
/// file is such a file, and exits 0 as it does under bash. A file that holds a NUL
/// byte is not text: it goes to `execve` unchanged, and the kernel's refusal comes
/// back as a spawn error, where bash would have said "cannot execute binary file".
pub(crate) struct Launch {
    /// The file handed to `execve`.
    pub(crate) program: PathBuf,
    /// The name the child sees as its argv[0].
    pub(crate) arg0: String,
    /// Arguments that come before the call's own.
    pub(crate) leading: Vec<OsString>,
}

/// Decides how `program`, the resolution of `name`, is started.
pub(crate) fn launch(
    search_dirs: &[PathBuf],
    program: &Path,
    name: &str,
) -> Result<Launch, ProcError> {
    if !is_script_without_interpreter(program) {
        return Ok(Launch {
            program: program.to_path_buf(),
            arg0: name.to_string(),
            leading: Vec::new(),
        });
    }
    match resolve(search_dirs, "bash") {
        Ok(bash) => Ok(Launch {
            program: bash,
            arg0: "bash".to_string(),
            leading: vec![program.as_os_str().to_os_string()],
        }),
        Err(_) => Err(ProcError::Spawn {
            program: name.to_string(),
            reason: "the file names no interpreter, and bash is not on the search path to run it as a script".to_string(),
        }),
    }
}

/// True for a file `execve` refuses with ENOEXEC that a shell would run: no `#!` and
/// no NUL byte in the first bytes. Every ELF and Mach-O header holds NUL bytes, so a
/// compiled program is never taken for a script. A file that cannot be read is not
/// one: `execve` reports why.
fn is_script_without_interpreter(program: &Path) -> bool {
    let Ok(file) = std::fs::File::open(program) else {
        return false;
    };
    let mut head = Vec::new();
    if file.take(SNIFF_BYTES).read_to_end(&mut head).is_err() {
        return false;
    }
    !(head.starts_with(b"#!") || head.contains(&0))
}

/// The only place in the workspace that constructs a `Command`.
#[allow(
    clippy::disallowed_methods,
    reason = "RealProc is the single adapter that starts processes; every other crate goes through the Proc trait"
)]
pub(crate) fn new_command(program: &Path) -> Command {
    Command::new(program)
}

/// Sends `SIGKILL` to the process group led by `pid`.
///
/// `Ok(true)` means the utility reported success, `Ok(false)` that it ran and
/// reported failure (the group may already be gone), and `Err` that it could not
/// run at all.
pub(crate) fn kill_group(tools: &[PathBuf], pid: u32) -> Result<bool, String> {
    signal_group(tools, pid, "KILL")
}

/// The same utility with another signal (a name or a number).
pub(crate) fn signal_group(tools: &[PathBuf], pid: u32, signal: &str) -> Result<bool, String> {
    let tool = tools
        .iter()
        .find(|tool| tool.is_file())
        .ok_or_else(|| format!("no kill utility found among {tools:?}"))?;
    let status = new_command(tool)
        .args(["-s", signal, "--"])
        .arg(format!("-{pid}"))
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("{}: {error}", tool.display()))?;
    Ok(status.success())
}

/// `128 + signal` for a signal death, the exit code otherwise.
pub(crate) fn exit_code(status: ExitStatus) -> i32 {
    status.code().or_else(|| status.signal().map(|signal| 128 + signal)).unwrap_or(UNKNOWN_EXIT)
}

/// When a call must be over: an instant, or never.
///
/// Decision `FU1-1`. A timeout that does not fit the platform's `Instant` (`Duration::MAX`,
/// `u64::MAX` seconds, anything beyond about 292 billion years on Linux) made `Instant + Duration`
/// panic. Such a deadline never comes before the program ends, so the call waits for the program,
/// as `timeout` and `sleep` do in bash for a number that large. The callers already saturate their
/// own sums (`wait.saturating_add(60)` in `mx-repo`) and expect this. A zero timeout and a
/// one-nanosecond timeout are ordinary small deadlines: they pass at once, and the call kills a
/// program that is still running.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadline(Option<Instant>);

impl Deadline {
    /// The deadline `timeout` from now.
    pub(crate) fn after(timeout: Duration) -> Self {
        Self(Instant::now().checked_add(timeout))
    }
}

impl From<Instant> for Deadline {
    fn from(at: Instant) -> Self {
        Self(Some(at))
    }
}

/// Polls `ready` with a short, growing pause until it is true or `deadline`
/// passes. `ready` is checked once more at the deadline, so a call that
/// finishes on the last instant still counts. A deadline that never comes
/// polls until `ready` is true.
pub(crate) fn wait_until(deadline: impl Into<Deadline>, mut ready: impl FnMut() -> bool) -> bool {
    let Deadline(deadline) = deadline.into();
    let mut pause = Duration::from_millis(1);
    loop {
        if ready() {
            return true;
        }
        let nap = match deadline {
            None => pause,
            Some(at) => {
                let now = Instant::now();
                if now >= at {
                    return false;
                }
                pause.min(at - now)
            }
        };
        thread::sleep(nap);
        pause = (pause * 2).min(Duration::from_millis(20));
    }
}

/// The absolute entries of a search path. A relative or empty entry means "the
/// current directory" to a child, so neither is searched and neither is passed on.
pub(crate) fn absolute_entries(search_path: &OsStr) -> Vec<PathBuf> {
    std::env::split_paths(search_path).filter(|dir| dir.is_absolute()).collect()
}

/// Finds the executable for `program`.
pub(crate) fn resolve(search_dirs: &[PathBuf], program: &str) -> Result<PathBuf, ProcError> {
    if program.contains('/') {
        let path = Path::new(program);
        if !path.is_absolute() {
            return Err(ProcError::RelativeProgram { program: program.to_string() });
        }
        return match fs_mode(path) {
            Some(mode) if mode & 0o111 != 0 => Ok(path.to_path_buf()),
            Some(_) => Err(ProcError::NotExecutable { program: program.to_string() }),
            None => Err(ProcError::NotFound { program: program.to_string() }),
        };
    }
    let mut found_but_not_executable = false;
    for dir in search_dirs {
        let candidate = dir.join(program);
        match fs_mode(&candidate) {
            Some(mode) if mode & 0o111 != 0 => return Ok(candidate),
            Some(_) => found_but_not_executable = true,
            None => {}
        }
    }
    if found_but_not_executable {
        Err(ProcError::NotExecutable { program: program.to_string() })
    } else {
        Err(ProcError::NotFound { program: program.to_string() })
    }
}

/// The permission bits of a regular file, following symlinks.
fn fs_mode(path: &Path) -> Option<u32> {
    let metadata = std::fs::metadata(path).ok()?;
    metadata.is_file().then(|| metadata.permissions().mode())
}

/// Collects one output stream on its own thread.
struct Capture {
    buffer: Arc<Mutex<Vec<u8>>>,
    done: Arc<AtomicBool>,
    reader: JoinHandle<std::io::Result<()>>,
}

impl Capture {
    fn start<R: Read + Send + 'static>(mut source: R) -> Self {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let done = Arc::new(AtomicBool::new(false));
        let (shared_buffer, shared_done) = (Arc::clone(&buffer), Arc::clone(&done));
        let reader = thread::spawn(move || {
            let mut chunk = [0_u8; 8192];
            let result = loop {
                match source.read(&mut chunk) {
                    Ok(0) => break Ok(()),
                    Ok(count) => lock(&shared_buffer).extend_from_slice(&chunk[..count]),
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(error) => break Err(error),
                }
            };
            shared_done.store(true, Ordering::Release);
            result
        });
        Self { buffer, done, reader }
    }

    fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// What has been read so far.
    fn snapshot(&self) -> Vec<u8> {
        lock(&self.buffer).clone()
    }

    /// The whole stream, once the reader has finished.
    fn finish(self) -> std::io::Result<Vec<u8>> {
        self.reader.join().map_err(|_| std::io::Error::other("the reader thread panicked"))??;
        Ok(std::mem::take(&mut *lock(&self.buffer)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::AtomicU32;
    use std::sync::mpsc;

    const SEARCH_PATH: &str = "/usr/bin:/bin";
    const LONG: Duration = Duration::from_secs(30);
    /// No test may wait longer than this for one call. A timeout kill that
    /// stops working would otherwise hang the run for as long as the child lives.
    const BOUND: Duration = Duration::from_secs(10);

    fn proc() -> RealProc {
        RealProc::new(SEARCH_PATH, Vec::new())
    }

    fn call(program: &str, args: &[&str]) -> ProcSpec {
        ProcSpec::command(program, args.iter().copied(), LONG)
    }

    /// Runs the call on its own thread and fails the test if it does not return
    /// within `BOUND`.
    fn run_bounded(proc: RealProc, spec: ProcSpec) -> Result<ProcOutput, ProcError> {
        let (sender, receiver) = mpsc::channel();
        drop(thread::spawn(move || drop(sender.send(proc.run(&spec)))));
        receiver.recv_timeout(BOUND).unwrap_or_else(|_| {
            panic!("RealProc did not return within {BOUND:?}: the timeout kill does not work")
        })
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    /// The `NAME=value` lines of a `printenv` run, as a map.
    fn env_of_child(proc: &RealProc, spec: &ProcSpec) -> BTreeMap<String, String> {
        let out = proc.run(spec).unwrap();
        assert_eq!(out.exit, ProcExit::Code(0));
        text(&out.stdout)
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    /// A directory under the system temp dir that is removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("mx-ports-{tag}-{}-{unique}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir.canonicalize().unwrap())
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// The path of a system binary such as `true`, wherever this machine keeps it.
    fn system_binary(name: &str) -> PathBuf {
        ["/usr/bin", "/bin"]
            .iter()
            .map(|dir| Path::new(dir).join(name))
            .find(|path| path.is_file())
            .unwrap_or_else(|| panic!("no {name} binary on this machine"))
    }

    #[cfg(target_os = "linux")]
    fn is_alive(pid: u32) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => false,
            Ok(stat) => stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.trim_start().chars().next())
                .is_some_and(|state| state != 'Z' && state != 'X'),
        }
    }

    #[test]
    fn true_exits_zero() {
        let out = proc().run(&call("true", &[])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(0));
        assert!(out.exit.success());
    }

    #[test]
    fn false_exits_one() {
        let out = proc().run(&call("false", &[])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(1));
        assert!(!out.exit.success());
    }

    #[test]
    fn a_child_that_kills_itself_with_sigkill_reports_137() {
        let out = proc().run(&call("sh", &["-c", "kill -9 $$"])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(137));
    }

    #[test]
    fn a_child_that_dies_of_sigterm_reports_143() {
        let out = proc().run(&call("sh", &["-c", "kill -TERM $$"])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(143));
    }

    #[test]
    fn an_ordinary_exit_code_passes_through() {
        let out = proc().run(&call("sh", &["-c", "exit 42"])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(42));
    }

    #[test]
    fn a_child_that_outlives_its_timeout_is_killed_and_reported_as_timed_out() {
        let spec = ProcSpec::command("sleep", ["30"], Duration::from_secs(1));
        let started = Instant::now();
        let out = run_bounded(proc(), spec).unwrap();
        let elapsed = started.elapsed();
        assert_eq!(out.exit, ProcExit::TimedOut);
        assert!(!out.exit.success());
        assert!(
            elapsed >= Duration::from_secs(1),
            "returned after {elapsed:?}, before the timeout"
        );
        assert!(elapsed < BOUND, "returned after {elapsed:?}");
        println!("sleep 30 with a 1 s timeout returned after {elapsed:?}");
    }

    #[test]
    fn output_written_before_the_timeout_is_kept() {
        let spec = ProcSpec::command("sh", ["-c", "echo before; sleep 30"], Duration::from_secs(1));
        let out = run_bounded(proc(), spec).unwrap();
        assert_eq!(out.exit, ProcExit::TimedOut);
        assert_eq!(text(&out.stdout), "before\n");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_timeout_kills_the_whole_process_group_and_not_only_the_program() {
        let spec =
            ProcSpec::command("sh", ["-c", "sleep 30 & echo $!; wait"], Duration::from_secs(1));
        let out = run_bounded(proc(), spec).unwrap();
        assert_eq!(out.exit, ProcExit::TimedOut);
        let grandchild: u32 =
            text(&out.stdout).trim().parse().expect("the shell prints its child's pid");
        let deadline = Instant::now() + Duration::from_secs(3);
        let gone = wait_until(deadline, || !is_alive(grandchild));
        assert!(gone, "the grandchild {grandchild} survived the timeout");
    }

    #[test]
    fn pipes_held_open_past_the_timeout_count_as_a_timeout() {
        let spec = ProcSpec::command("sh", ["-c", "sleep 30 & echo done"], Duration::from_secs(1));
        let out = run_bounded(proc(), spec).unwrap();
        assert_eq!(out.exit, ProcExit::TimedOut);
        assert_eq!(text(&out.stdout), "done\n");
    }

    /// Runs `spec` on its own thread and tells an answer from a panic from a hang. A timeout the
    /// platform's time type cannot hold once made the call panic (decision `FU1-1`).
    fn run_watched(spec: ProcSpec) -> Result<Result<ProcOutput, ProcError>, String> {
        let (sender, receiver) = mpsc::channel();
        drop(thread::spawn(move || drop(sender.send(proc().run(&spec)))));
        receiver.recv_timeout(BOUND).map_err(|error| match error {
            mpsc::RecvTimeoutError::Disconnected => "the call panicked".to_string(),
            mpsc::RecvTimeoutError::Timeout => format!("the call did not return within {BOUND:?}"),
        })
    }

    /// A child that is still running for a moment and then prints, so a deadline that counts as
    /// already passed shows as a timeout and a deadline that never comes shows as this output.
    const SHORT_JOB: &str = "sleep 0.3; echo finished";

    fn assert_oversized_timeout_waits_for_the_child(timeout: Duration) {
        let spec = ProcSpec::command("sh", ["-c", SHORT_JOB], timeout);
        let answer = run_watched(spec).unwrap_or_else(|why| panic!("timeout {timeout:?}: {why}"));
        let out = answer.unwrap_or_else(|error| panic!("timeout {timeout:?}: {error}"));
        assert_eq!(
            out.exit,
            ProcExit::Code(0),
            "timeout {timeout:?} expired a child that was still running"
        );
        assert_eq!(text(&out.stdout), "finished\n", "timeout {timeout:?}");
    }

    fn assert_tiny_timeout_kills_a_long_child(timeout: Duration) {
        let spec = ProcSpec::command("sleep", ["30"], timeout);
        let started = Instant::now();
        let answer = run_watched(spec).unwrap_or_else(|why| panic!("timeout {timeout:?}: {why}"));
        let out = answer.unwrap_or_else(|error| panic!("timeout {timeout:?}: {error}"));
        assert_eq!(out.exit, ProcExit::TimedOut, "timeout {timeout:?}");
        let elapsed = started.elapsed();
        assert!(elapsed < Duration::from_secs(5), "timeout {timeout:?} returned after {elapsed:?}");
    }

    #[test]
    fn a_timeout_of_duration_max_waits_for_the_child_and_does_not_panic() {
        assert_oversized_timeout_waits_for_the_child(Duration::MAX);
    }

    #[test]
    fn a_timeout_of_u64_max_seconds_waits_for_the_child_and_does_not_panic() {
        assert_oversized_timeout_waits_for_the_child(Duration::from_secs(u64::MAX));
    }

    #[test]
    fn a_timeout_of_i64_max_seconds_waits_for_the_child_and_does_not_panic() {
        assert_oversized_timeout_waits_for_the_child(Duration::from_secs(u64::MAX / 2));
    }

    #[test]
    fn a_timeout_the_platform_clock_can_still_hold_waits_for_the_child() {
        assert_oversized_timeout_waits_for_the_child(Duration::from_secs(1 << 62));
    }

    #[test]
    fn a_zero_timeout_times_out_a_child_that_is_still_running() {
        assert_tiny_timeout_kills_a_long_child(Duration::ZERO);
    }

    #[test]
    fn a_timeout_of_one_nanosecond_times_out_a_child_that_is_still_running() {
        assert_tiny_timeout_kills_a_long_child(Duration::from_nanos(1));
    }

    /// A shell that leaves a grandchild in a session of its own holding the output pipes. The
    /// group kill cannot reach it, so the call waits out the post-kill grace for the pipes.
    const PIPE_HOLDER: &str = "setsid sleep 4 & echo held; sleep 30";

    #[test]
    fn the_wait_for_pipes_after_a_kill_lasts_about_the_grace_and_no_longer() {
        let timeout = Duration::from_secs(1);
        let started = Instant::now();
        let out =
            run_bounded(proc(), ProcSpec::command("sh", ["-c", PIPE_HOLDER], timeout)).unwrap();
        let elapsed = started.elapsed();
        assert_eq!(out.exit, ProcExit::TimedOut);
        assert_eq!(text(&out.stdout), "held\n");
        assert!(
            elapsed + Duration::from_millis(100) >= timeout + KILL_GRACE,
            "returned after {elapsed:?}: the grace for the pipes was cut short"
        );
        assert!(
            elapsed < timeout + KILL_GRACE + Duration::from_secs(2),
            "returned after {elapsed:?}: the grace for the pipes was not bounded"
        );
    }

    #[test]
    fn a_program_that_ignores_sigterm_is_killed_within_the_grace_after_the_deadline() {
        let timeout = Duration::from_secs(1);
        let started = Instant::now();
        let spec = ProcSpec::command("sh", ["-c", "trap '' TERM; sleep 30"], timeout);
        let out = run_bounded(proc(), spec).unwrap();
        let elapsed = started.elapsed();
        assert_eq!(out.exit, ProcExit::TimedOut);
        assert!(elapsed >= timeout, "returned after {elapsed:?}, before the deadline");
        assert!(
            elapsed < timeout + KILL_GRACE + Duration::from_secs(1),
            "returned after {elapsed:?}"
        );
    }

    #[test]
    fn wait_until_checks_readiness_once_more_when_the_deadline_has_passed() {
        let mut calls = 0;
        assert!(wait_until(Instant::now(), || {
            calls += 1;
            true
        }));
        assert_eq!(calls, 1);
        let mut calls = 0;
        let started = Instant::now();
        assert!(!wait_until(Instant::now(), || {
            calls += 1;
            false
        }));
        assert_eq!(calls, 1, "a passed deadline is checked once and then given up");
        assert!(started.elapsed() < Duration::from_millis(200));
    }

    #[test]
    fn wait_until_with_a_deadline_that_never_comes_polls_until_ready() {
        let mut calls = 0;
        assert!(wait_until(Deadline::after(Duration::MAX), || {
            calls += 1;
            calls == 4
        }));
        assert_eq!(calls, 4);
    }

    #[test]
    fn a_missing_kill_utility_is_reported_and_the_program_is_still_killed() {
        let spec = ProcSpec::command("sleep", ["30"], Duration::from_secs(1));
        let broken = proc().with_group_kill_tool("/nonexistent/kill");
        let error = run_bounded(broken, spec).unwrap_err();
        assert!(matches!(error, ProcError::KillFailed { .. }), "got {error:?}");
    }

    #[test]
    fn the_child_sees_only_path_and_lc_all_when_nothing_is_allowed() {
        let ambient: Vec<String> = std::env::vars_os()
            .filter_map(|(name, _)| name.into_string().ok())
            .filter(|name| name != "PATH" && name != "LC_ALL")
            .collect();
        assert!(
            !ambient.is_empty(),
            "the test process has no other variable, so this proves nothing"
        );
        let seen = env_of_child(&proc(), &call("printenv", &[]));
        let names: BTreeSet<&str> = seen.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            BTreeSet::from(["LC_ALL", "PATH"]),
            "the child saw more than PATH and LC_ALL"
        );
        for name in &ambient {
            assert!(!seen.contains_key(name), "{name} reached the child");
        }
        println!("{} ambient variables checked, none reached the child", ambient.len());
    }

    #[test]
    fn a_variable_in_the_base_environment_reaches_the_child() {
        let proc = RealProc::new(
            SEARCH_PATH,
            vec![("MX_PLANTED".to_string(), "planted-value".to_string())],
        );
        let out = proc.run(&call("printenv", &["MX_PLANTED"])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(0));
        assert_eq!(text(&out.stdout), "planted-value\n");
        let other = proc.run(&call("printenv", &["MX_NOT_PLANTED"])).unwrap();
        assert_eq!(other.exit, ProcExit::Code(1), "an unplanted variable appeared in the child");
    }

    #[test]
    fn from_process_env_copies_only_the_allowed_names_the_process_has() {
        let (name, value) = std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .find(|(name, _)| name != "PATH" && name != "LC_ALL")
            .expect("the test process has no variable to allow");
        let proc =
            RealProc::from_process_env(SEARCH_PATH, &[name.as_str(), "MX_NO_SUCH_VARIABLE_1"]);
        let seen = env_of_child(&proc, &call("printenv", &[]));
        assert_eq!(seen.get(&name), Some(&value));
        assert!(!seen.contains_key("MX_NO_SUCH_VARIABLE_1"));
        assert_eq!(seen.len(), 3, "expected the allowed name, PATH and LC_ALL, got {seen:?}");
    }

    #[test]
    fn a_calls_own_variables_reach_the_child_and_beat_the_base_environment() {
        let proc = RealProc::new(SEARCH_PATH, vec![("MX_SHARED".to_string(), "base".to_string())]);
        let spec = call("printenv", &[]).env("MX_SHARED", "call").env("MX_CALL_ONLY", "1");
        let seen = env_of_child(&proc, &spec);
        assert_eq!(seen.get("MX_SHARED").map(String::as_str), Some("call"));
        assert_eq!(seen.get("MX_CALL_ONLY").map(String::as_str), Some("1"));
    }

    #[test]
    fn path_and_lc_all_belong_to_the_adapter_and_a_call_cannot_override_them() {
        let spec = call("printenv", &[]).env("LC_ALL", "de_DE.UTF-8").env("PATH", "/nonexistent");
        let seen = env_of_child(&proc(), &spec);
        assert_eq!(seen.get("LC_ALL").map(String::as_str), Some("C"));
        assert_eq!(seen.get("PATH").map(String::as_str), Some(SEARCH_PATH));
    }

    #[test]
    fn a_calls_locale_becomes_lc_all_and_env_still_cannot_set_it() {
        let seen = env_of_child(&proc(), &call("printenv", &[]).locale("en_US.UTF-8"));
        assert_eq!(seen.get("LC_ALL").map(String::as_str), Some("en_US.UTF-8"));
        let seen = env_of_child(
            &proc(),
            &call("printenv", &[]).locale("C.UTF-8").env("LC_ALL", "de_DE.UTF-8"),
        );
        assert_eq!(seen.get("LC_ALL").map(String::as_str), Some("C.UTF-8"));
    }

    #[test]
    fn a_locale_that_is_not_a_plain_name_falls_back_to_c() {
        for bad in ["", "x y", "a;b", "$(id)", "/etc/passwd", "a\nb", "é"] {
            let seen = env_of_child(&proc(), &call("printenv", &[]).locale(bad));
            assert_eq!(seen.get("LC_ALL").map(String::as_str), Some("C"), "{bad:?}");
        }
    }

    #[test]
    fn standard_output_and_standard_error_are_captured_separately() {
        let out = proc().run(&call("sh", &["-c", "echo to-out; echo to-err >&2"])).unwrap();
        assert_eq!(text(&out.stdout), "to-out\n");
        assert_eq!(text(&out.stderr), "to-err\n");
    }

    #[test]
    fn standard_input_reaches_the_child() {
        let out = proc().run(&call("cat", &[]).stdin("typed input")).unwrap();
        assert_eq!(text(&out.stdout), "typed input");
    }

    #[test]
    fn a_child_with_no_input_reads_end_of_file_at_once() {
        let out = run_bounded(proc(), call("cat", &[])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(0));
        assert!(out.stdout.is_empty());
    }

    #[test]
    fn the_working_directory_is_applied() {
        let dir = TempDir::new("cwd");
        let out = proc().run(&call("pwd", &[]).cwd(dir.path())).unwrap();
        assert_eq!(text(&out.stdout).trim_end(), dir.path().to_str().unwrap());
    }

    #[test]
    fn arguments_are_passed_as_given_and_no_shell_reads_them() {
        let out = proc().run(&call("printf", &["%s\n", "a b", "$HOME", ";", "*"])).unwrap();
        assert_eq!(text(&out.stdout), "a b\n$HOME\n;\n*\n");
    }

    #[test]
    fn a_program_is_found_in_the_first_search_path_directory_that_holds_it() {
        let first = TempDir::new("first");
        let second = TempDir::new("second");
        std::os::unix::fs::symlink(system_binary("false"), first.path().join("mx-tool")).unwrap();
        std::os::unix::fs::symlink(system_binary("true"), second.path().join("mx-tool")).unwrap();
        let search = std::env::join_paths([first.path(), second.path()]).unwrap();
        let out = RealProc::new(search, Vec::new()).run(&call("mx-tool", &[])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(1), "the second directory won over the first");
    }

    #[test]
    fn a_non_executable_file_is_skipped_for_a_later_executable_one() {
        let first = TempDir::new("plain");
        let second = TempDir::new("exec");
        std::fs::write(first.path().join("mx-tool"), "not a program").unwrap();
        std::os::unix::fs::symlink(system_binary("true"), second.path().join("mx-tool")).unwrap();
        let search = std::env::join_paths([first.path(), second.path()]).unwrap();
        let out = RealProc::new(search, Vec::new()).run(&call("mx-tool", &[])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(0));
    }

    #[test]
    fn a_file_that_is_not_executable_is_named_as_such() {
        let dir = TempDir::new("plain-only");
        std::fs::write(dir.path().join("mx-tool"), "not a program").unwrap();
        let error = RealProc::new(dir.path(), Vec::new()).run(&call("mx-tool", &[])).unwrap_err();
        assert_eq!(error, ProcError::NotExecutable { program: "mx-tool".to_string() });
    }

    #[test]
    fn a_program_that_is_nowhere_on_the_path_is_not_found() {
        let error = proc().run(&call("mx-no-such-program", &[])).unwrap_err();
        assert_eq!(error, ProcError::NotFound { program: "mx-no-such-program".to_string() });
    }

    #[test]
    fn relative_and_empty_search_path_entries_are_skipped() {
        // A relative entry that reaches the directory holding `true` from the
        // test's working directory. A search that honoured it would find the
        // program, so the test cannot pass by the entry pointing nowhere.
        let holder = system_binary("true").parent().unwrap().to_path_buf();
        let depth = std::env::current_dir().unwrap().components().count() - 1;
        let mut relative = PathBuf::new();
        for _ in 0..depth {
            relative.push("..");
        }
        relative.push(holder.strip_prefix("/").unwrap());
        assert!(relative.join("true").is_file(), "{relative:?} does not reach true");
        for search in [relative.into_os_string(), OsString::new(), OsString::from(":")] {
            let error =
                RealProc::new(search.clone(), Vec::new()).run(&call("true", &[])).unwrap_err();
            assert_eq!(
                error,
                ProcError::NotFound { program: "true".to_string() },
                "path {search:?}"
            );
        }
    }

    #[test]
    fn the_child_gets_only_the_absolute_entries_of_the_search_path_as_path() {
        let proc = RealProc::new("/usr/bin:rel:/bin::sub/dir", Vec::new());
        let seen = env_of_child(&proc, &call("printenv", &[]));
        assert_eq!(seen.get("PATH").map(String::as_str), Some("/usr/bin:/bin"));
    }

    #[test]
    fn a_program_name_with_a_slash_must_be_absolute() {
        let error = proc().run(&call("./true", &[])).unwrap_err();
        assert_eq!(error, ProcError::RelativeProgram { program: "./true".to_string() });
        let absolute = system_binary("true");
        let out = proc().run(&call(absolute.to_str().unwrap(), &[])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(0));
    }

    /// A mode 755 file `name` in `dir` holding exactly `bytes`.
    fn executable(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// `run`, retried while the kernel says "Text file busy". A test that writes an
    /// executable and starts it at once can meet another test's child between its
    /// fork and its exec, which still holds the write descriptor.
    fn run_text_file_busy_retried(
        proc: &RealProc,
        spec: &ProcSpec,
    ) -> Result<ProcOutput, ProcError> {
        for _ in 0..100 {
            match proc.run(spec) {
                Err(ProcError::Spawn { reason, .. }) if reason.contains("Text file busy") => {
                    thread::sleep(Duration::from_millis(20));
                }
                other => return other,
            }
        }
        proc.run(spec)
    }

    /// A search path of `dir` and the system directories.
    fn search_with(dir: &TempDir) -> RealProc {
        let dirs =
            std::iter::once(dir.path().to_path_buf()).chain(std::env::split_paths(SEARCH_PATH));
        RealProc::new(std::env::join_paths(dirs).unwrap(), Vec::new())
    }

    // Decision P5B-1. `execve` answers ENOEXEC for a text file that names no
    // interpreter, and a shell then runs the file as a shell script. The bash
    // orchestrator started its helper that way, so the port does too.
    #[test]
    fn a_text_file_without_an_interpreter_line_runs_as_a_shell_script_as_bash_runs_it() {
        let dir = TempDir::new("noshebang");
        // `BASH_VERSION` is set by bash alone, so a stand-in shell would not print `bash`.
        executable(
            &dir,
            "mx-tool",
            b"printf 'ran %s %s %s\n' \"$1\" \"$0\" \"${BASH_VERSION:+bash}\"\nexit 3\n",
        );
        let out = search_with(&dir).run(&call("mx-tool", &["one"])).unwrap();
        let script = dir.path().join("mx-tool");
        assert_eq!(text(&out.stdout), format!("ran one {} bash\n", script.display()));
        assert_eq!(out.exit, ProcExit::Code(3));
    }

    #[test]
    fn an_empty_executable_file_runs_and_exits_zero_as_it_does_under_bash() {
        let dir = TempDir::new("empty");
        executable(&dir, "mx-tool", b"");
        let out = search_with(&dir).run(&call("mx-tool", &[])).unwrap();
        assert_eq!(out.exit, ProcExit::Code(0));
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
    }

    #[test]
    fn a_file_with_an_interpreter_line_is_started_by_that_interpreter_not_by_bash() {
        // `cat` prints the file it is given. Bash would read `#!/bin/cat` as a
        // comment and print nothing.
        let dir = TempDir::new("shebang");
        executable(&dir, "mx-tool", b"#!/bin/cat\nhello\n");
        let out = run_text_file_busy_retried(&search_with(&dir), &call("mx-tool", &[])).unwrap();
        assert_eq!(text(&out.stdout), "#!/bin/cat\nhello\n");
    }

    #[test]
    fn a_file_the_kernel_refuses_that_is_not_text_is_not_handed_to_bash() {
        let dir = TempDir::new("binary");
        executable(&dir, "mx-tool", b"\x00\x01\x02 not a program\necho ran\n");
        let error =
            run_text_file_busy_retried(&search_with(&dir), &call("mx-tool", &[])).unwrap_err();
        let ProcError::Spawn { program, reason } = error else {
            panic!("expected a spawn error, got {error:?}");
        };
        assert_eq!(program, "mx-tool");
        assert!(reason.contains("Exec format error"), "{reason}");
    }

    #[test]
    fn a_script_without_an_interpreter_line_and_no_bash_to_run_it_is_named() {
        let dir = TempDir::new("nobash");
        executable(&dir, "mx-tool", b"echo ran\n");
        let error = RealProc::new(dir.path(), Vec::new()).run(&call("mx-tool", &[])).unwrap_err();
        let ProcError::Spawn { program, reason } = error else {
            panic!("expected a spawn error, got {error:?}");
        };
        assert_eq!(program, "mx-tool");
        assert!(reason.contains("bash"), "{reason}");
    }

    #[test]
    fn the_child_sees_the_name_it_was_called_by_as_its_argv_zero() {
        let out = proc().run(&call("sh", &["-c", "printf %s \"$0\"", "named-zero"])).unwrap();
        assert_eq!(text(&out.stdout), "named-zero");
    }
}
