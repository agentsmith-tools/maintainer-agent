//! The lifecycle of a pass, driven in process against a scripted world.
//!
//! Every external program except `bash`, `sed`, `grep`, `tail` and `mktemp` (the
//! profile loader, the doctrine substitution, the failure classifier and the
//! prompt file, which are real) is answered by [`World`], which records each call
//! in one global order with its argument vector, its environment and its working
//! directory. The agent is a closure. No test starts `gh`, `git`, `flock`, a
//! backend or a notification.
//!
//! The exit trap is process-global, so the tests take turns.

use mx_backends::{Backend, BackendCtx, Export, Host, PlanRefusal, RunPlan, RunRequest};
use mx_core::NonEmpty;
use mx_ports::{
    Pipe, PipelineOutcome, PipelineSpec, Proc, ProcError, ProcExit, ProcOutput, ProcSpec, RealProc,
    Sink, Source, StageSpec,
};
use mx_run::env::Env;
use mx_run::exec::Adapters;
use mx_run::lock::{LockOpenError, RunLock};
use mx_run::{Invocation, Services};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const TOKEN: &str = "ghp_FIXTURE0123456789abcdefghij";
const EPOCH: i64 = 1_767_225_600;
const STAMP: &str = "2026-01-01T00-00";
const ISO: &str = "2026-01-01T00:00:00+00:00";
const RUN_ID: &str = "2026-01-01T00-00-review";
const MASK: &str = "REDACTED_BY_MAINTAINER_ROTATE_THIS_SECRET";
/// What `scripts/cost-guard.py check` prints for a run that may go ahead: every line it prints, in its order.
const GUARD_OK: &str = "verdict=ok\ncap_usd=25.00\ncap_basis=ceiling:3\nday_usd=0.000000\nday_max_usd=200.00\nmonth_usd=0.000000\nmonth_max_usd=2000.00\nunknown_runs=0\nalert=none\nalert_scope=\nalert_text=\n";
/// The sentence the guard puts in `message=` when the last 24 hours are over the limit.
const GUARD_STOP: &str = "spend limit reached: the last 24 hours cost 210.00 USD across all profiles, at or over COST_DAY_MAX_USD 200.00";

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

// ----- the world ------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Reply {
    rc: i32,
    out: String,
    err: String,
}

fn reply(rc: i32, out: &str) -> Reply {
    Reply { rc, out: out.to_string(), err: String::new() }
}

/// What `df -Pk` prints for one mount with `avail` KiB free.
fn df_text(avail: u64, mount: &str) -> String {
    format!(
        "Filesystem     1024-blocks      Used Available Capacity Mounted on\n/dev/fx        100000000   1000000 {avail:>9}       1% {mount}\n"
    )
}

#[derive(Debug, Clone)]
struct Call {
    key: String,
    argv: Vec<String>,
    env: BTreeMap<String, String>,
    cwd: Option<PathBuf>,
    stdin: Option<PathBuf>,
    /// Which port the call came through: `proc` or `pipe`.
    via: &'static str,
}

type Agent = Box<dyn FnMut(&PipelineSpec) -> Result<PipelineOutcome, ProcError> + Send>;

#[derive(Default)]
struct Inner {
    calls: Vec<Call>,
    queues: HashMap<String, VecDeque<Reply>>,
    fixed: HashMap<String, Reply>,
}

type Hook = Box<dyn FnMut() + Send>;

struct World {
    real: RealProc,
    inner: Mutex<Inner>,
    agent: Mutex<Agent>,
    hooks: Mutex<HashMap<String, Hook>>,
    /// Once set, the pipe port refuses every call, as the live set does after a stop.
    pipe_closed: std::sync::atomic::AtomicBool,
}

const REAL_TOOLS: [&str; 5] = ["bash", "sed", "grep", "tail", "mktemp"];

fn tool_of(argv0: &str) -> String {
    Path::new(argv0).file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

fn key_of(argv: &[String]) -> String {
    let tool = tool_of(&argv[0]);
    let word = |index: usize| argv.get(index).cloned().unwrap_or_default();
    match tool.as_str() {
        "gh" => format!("gh {} {}", word(1), word(2)),
        "maintainer" | "date" | "id" | "loginctl" => format!("{tool} {}", word(1)),
        // `flock -w 3600 9` is the profile lock and `flock -n 8` the host slot, by the descriptor.
        "flock" => format!("flock {}", argv.last().cloned().unwrap_or_default()),
        // The diagnosis of a refused disk floor: `timeout 10 du -xk --max-depth=1 -- <dir>`.
        "timeout" if word(2) == "du" => "du".to_string(),
        // The spend guard is `python3 <script> check ...` or `python3 <script> suspect ...`.
        "python3" => format!("python3 {}", word(2)),
        // `systemctl --user show-environment`, the delay and accuracy the cadence gate and the
        // catch-up spread read, and the timer and the service the overdue check reads, each by
        // its unit.
        "systemctl" if word(2) == "show-environment" => "systemctl env".to_string(),
        "systemctl" if argv.last().is_some_and(|last| last == "AccuracyUSec") => {
            "systemctl delay".to_string()
        }
        "systemctl" if argv.last().is_some_and(|last| last == "TimeoutStartUSec") => {
            format!("systemctl timeout {}", word(4))
        }
        "systemctl" => format!("systemctl timer {}", word(4)),
        // The schedule it was asked about is the last word.
        "systemd-analyze" => {
            format!("systemd-analyze {}", argv.last().cloned().unwrap_or_default())
        }
        _ => tool,
    }
}

impl World {
    fn new() -> Arc<Self> {
        let agent: Agent = Box::new(|spec| {
            let stage = spec.stages.first();
            if let Sink::AppendFile(log) = &stage.stdout {
                append(log, "agent says hello\n");
            }
            Ok(PipelineOutcome { exits: vec![ProcExit::Code(0)] })
        });
        let world = Self {
            real: RealProc::new("/usr/bin:/bin", Vec::new()),
            inner: Mutex::new(Inner::default()),
            agent: Mutex::new(agent),
            hooks: Mutex::new(HashMap::new()),
            pipe_closed: std::sync::atomic::AtomicBool::new(false),
        };
        world.defaults();
        Arc::new(world)
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fix(&self, key: &str, r: Reply) {
        self.inner().fixed.insert(key.to_string(), r);
        self.inner().queues.remove(key);
    }

    fn queue(&self, key: &str, replies: Vec<Reply>) {
        self.inner().queues.insert(key.to_string(), replies.into());
    }

    fn defaults(&self) {
        self.fix("gh auth switch", reply(0, ""));
        self.fix("gh api user", reply(0, "fxacct\n"));
        self.fix("gh auth token", reply(0, &format!("{TOKEN}\n")));
        self.fix(
            "maintainer start",
            reply(0, &format!("=== maintainer {RUN_ID} ===\nskill        fixture-skill\n")),
        );
        self.fix("maintainer finish", reply(0, &format!("finished {RUN_ID}\n")));
        self.fix("maintainer digest", reply(0, "digest-line-from-helper\n"));
        self.fix("maintainer run-lease", reply(0, ""));
        self.fix("maintainer failed", reply(0, ""));
        self.fix("maintainer abort", reply(0, ""));
        self.fix("python3 check", reply(0, GUARD_OK));
        self.fix("python3 suspect", reply(0, ""));
        self.fix("date +%s", reply(0, &format!("{EPOCH}\n")));
        self.fix("date +%Y-%m-%dT%H-%M", reply(0, &format!("{STAMP}\n")));
        self.fix("date -Is", reply(0, &format!("{ISO}\n")));
        // A free disk of 94 GiB for every mount `df` is asked about.
        self.fix("df", reply(0, &df_text(99_000_000, "/fx")));
        // A directory `du` has nothing to say about, as a `du` killed by its timeout.
        self.fix("du", reply(0, ""));
        for key in [
            "flock 9",
            "flock 8",
            "sleep",
            "notify-send",
            "git",
            "sh",
            "loginctl show-user",
            "loginctl show-session",
        ] {
            self.fix(key, reply(0, ""));
        }
        // No user session, and a timer whose delay cannot be read: the overdue check judges
        // nothing and the cadence gate keeps no tolerance, until a test scripts a session.
        self.fix("systemctl env", reply(1, ""));
        self.fix("systemctl delay", reply(1, ""));
        self.fix("id -u", reply(0, "1000\n"));
        self.fix("id -un", reply(0, "fixture-user\n"));
    }

    /// Runs `hook` each time `key` is answered, before the answer returns.
    fn on_call(&self, key: &str, hook: Hook) {
        self.hooks.lock().unwrap_or_else(PoisonError::into_inner).insert(key.to_string(), hook);
    }

    fn take(&self, key: &str) -> Reply {
        if let Some(hook) = self.hooks.lock().unwrap_or_else(PoisonError::into_inner).get_mut(key) {
            hook();
        }
        let mut inner = self.inner();
        if let Some(queue) = inner.queues.get_mut(key)
            && let Some(next) = queue.pop_front()
        {
            return next;
        }
        inner.fixed.get(key).cloned().unwrap_or_else(|| panic!("unscripted call: {key}"))
    }

    fn set_agent(&self, agent: Agent) {
        *self.agent.lock().unwrap_or_else(PoisonError::into_inner) = agent;
    }

    fn calls(&self) -> Vec<Call> {
        self.inner().calls.clone()
    }

    fn record(
        &self,
        key: &str,
        argv: &[String],
        env: &[(String, String)],
        cwd: Option<PathBuf>,
        stdin: Option<PathBuf>,
        via: &'static str,
    ) {
        self.inner().calls.push(Call {
            key: key.to_string(),
            argv: argv.to_vec(),
            env: env.iter().cloned().collect(),
            cwd,
            stdin,
            via,
        });
    }
}

fn append(path: &Path, text: &str) {
    use std::io::Write;
    // Only the failed-fold case makes a run's log a directory, on purpose; any other write failure is a setup bug.
    if path.is_dir() {
        return;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

impl Proc for World {
    fn run(&self, spec: &ProcSpec) -> Result<ProcOutput, ProcError> {
        let argv: Vec<String> = spec.argv.as_slice().to_vec();
        if REAL_TOOLS.contains(&tool_of(&argv[0]).as_str()) {
            return self.real.run(spec);
        }
        let key = key_of(&argv);
        self.record(&key, &argv, &spec.env, spec.cwd.clone(), None, "proc");
        let r = self.take(&key);
        Ok(ProcOutput {
            exit: ProcExit::Code(r.rc),
            stdout: r.out.into_bytes(),
            stderr: r.err.into_bytes(),
        })
    }
}

impl Pipe for World {
    fn run_pipeline(&self, spec: &PipelineSpec) -> Result<PipelineOutcome, ProcError> {
        let stage = spec.stages.first();
        let argv: Vec<String> = stage.argv.as_slice().to_vec();
        let key = key_of(&argv);
        let stdin = match &stage.stdin {
            Source::File(path) => Some(path.clone()),
            _ => None,
        };
        if self.pipe_closed.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(ProcError::Spawn {
                program: argv[0].clone(),
                reason: "the orchestrator is stopping, so no stage starts".to_string(),
            });
        }
        self.record(&key, &argv, &stage.env, stage.cwd.clone(), stdin, "pipe");
        if tool_of(&argv[0]) == "claude" {
            let mut agent = self.agent.lock().unwrap_or_else(PoisonError::into_inner);
            return (*agent)(spec);
        }
        let r = self.take(&key);
        if let Sink::AppendFile(log) = &stage.stdout {
            append(log, &r.out);
            append(log, &r.err);
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(r.rc)] })
    }
}

// ----- the backend ------------------------------------------------------------------

#[derive(Clone)]
struct FakeBackend {
    rehearsal: bool,
    wall: Option<Export>,
    allowed: Option<&'static [&'static str]>,
    check: Result<(), String>,
    refuse_plan: Option<String>,
    /// Lines the plan asks the executor to append to the log before the pipeline.
    notes: Vec<String>,
    /// What the plan adds to its stage's environment, as `p2b`'s opencode adds its key.
    stage_env: Vec<(String, String)>,
    /// The working directory the plan names for its stage.
    stage_cwd: Option<PathBuf>,
    /// What `check` and `plan` saw in the variable set, as `check: NAME=value`.
    seen: Arc<Mutex<Vec<String>>>,
}

impl FakeBackend {
    fn look(&self, step: &str, ctx: &BackendCtx) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        for name in ["MAINTAINER_SETTINGS", "MAINTAINER_CURSOR_DIR", "MAINTAINER_RUN_BUDGET_USD"] {
            seen.push(format!("{step}: {name}={}", ctx.var(name).unwrap_or("<unset>")));
        }
    }
}

impl Backend for FakeBackend {
    fn name(&self) -> &'static str {
        "claude"
    }

    fn declares_rehearsal(&self) -> bool {
        self.rehearsal
    }

    fn rehearsal_wall(&self, _ctx: &BackendCtx, _host: &dyn Host) -> Option<Export> {
        self.wall.clone()
    }

    fn allowed_tasks(&self) -> Option<&'static [&'static str]> {
        self.allowed
    }

    fn check(&self, ctx: &BackendCtx, _host: &dyn Host) -> Result<(), String> {
        self.look("check", ctx);
        self.check.clone()
    }

    fn plan(
        &self,
        ctx: &BackendCtx,
        _host: &dyn Host,
        request: &RunRequest,
    ) -> Result<RunPlan, PlanRefusal> {
        self.look("plan", ctx);
        if let Some(note) = &self.refuse_plan {
            return Err(PlanRefusal { log_note: note.clone() });
        }
        let mut stage = StageSpec::new(NonEmpty::new("claude".to_string(), ["-p".to_string()]));
        stage.env =
            vec![("PLAN_VAR".to_string(), ctx.var("MAINTAINER_POST").unwrap_or("?").to_string())];
        stage.env.extend(self.stage_env.clone());
        stage.cwd.clone_from(&self.stage_cwd);
        stage.stdin = Source::File(request.prompt_file.clone());
        stage.stdout = Sink::AppendFile(request.log.clone());
        stage.stderr = Sink::SameAsStdout;
        Ok(RunPlan {
            log_notes: self.notes.clone(),
            exports: vec![Export { name: "BACKEND_EXPORT".to_string(), value: "1".to_string() }],
            pipeline: PipelineSpec {
                stages: NonEmpty::new(stage, []),
                timeout: Duration::from_hours(1),
            },
        })
    }
}

// ----- the fixture ------------------------------------------------------------------

struct Fx {
    root: PathBuf,
    home: PathBuf,
    state: PathBuf,
    tree: PathBuf,
    world: Arc<World>,
    env: BTreeMap<String, String>,
    backend: FakeBackend,
    lock_fails: bool,
    /// When set, every attempt to open a host slot fails with this error.
    slot_fails: Option<LockOpenError>,
    /// The search paths the process adapters were built with, in order.
    paths: Arc<Mutex<Vec<String>>>,
    /// The descriptor and the canonical path of the lock file the run opened.
    lock_fd: Arc<Mutex<Option<(i32, PathBuf)>>>,
    /// Every host slot file the run opened, in order.
    slots: Arc<Mutex<Vec<SlotOpen>>>,
}

/// One `exec 8>"$slot"` of the run.
#[derive(Debug, Clone)]
struct SlotOpen {
    fd: i32,
    path: PathBuf,
    /// How many slots opened before this one were still open on their descriptors when this one
    /// was opened. The real descriptor is one number, so anything above 0 is a slot the run did
    /// not release before it took the next, which `open_host_slot` refuses.
    held_before: usize,
}

struct Out {
    rc: i32,
    stdout: String,
    stderr: String,
}

fn real_lib(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../lib").join(name)
}

impl Fx {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("mx-run-life-{tag}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        let home = root.join("home");
        let state = home.join(".local/state/fx-maint");
        let tree = root.join("tree");
        for dir in [
            home.join(".local/bin"),
            state.join("checkout/.git"),
            tree.join("lib/backends"),
            tree.join("scripts"),
            tree.join("profiles/fx/prompts"),
            root.join("tmp"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let put = |path: PathBuf, text: &str| std::fs::write(path, text).unwrap();
        put(tree.join("lib/profile.sh"), "maintainer_scrub_secret() { :; }\n");
        // Read as text and drop CRs: a CRLF checkout would make `GH_TRIES='3\r'` abort the run.
        let defaults = std::fs::read_to_string(real_lib("defaults.env")).unwrap();
        put(tree.join("lib/defaults.env"), &defaults.replace("\r\n", "\n"));
        std::fs::copy(real_lib("failure-shapes.json"), tree.join("lib/failure-shapes.json"))
            .unwrap();
        put(
            tree.join("lib/preamble-core.md"),
            "CORE doctrine for __MAINTAINER__ working on __SLUG__ (again __MAINTAINER__)\n",
        );
        put(tree.join("lib/prose-style.md"), "PROSE-STYLE rules\n");
        put(tree.join("VERSION"), "version=9.9.9\ncommit=abc1234\n");
        // The world answers for `python3`, and a run refuses a tree with no guard script to run.
        put(tree.join("scripts/cost-guard.py"), "# the scripted world answers for python3\n");
        // The overdue check asks for `systemctl` by `command -v`, so the fixture has one on the path
        // it builds, whatever the machine running the tests has.
        let systemctl = home.join(".local/bin/systemctl");
        put(systemctl.clone(), "#!/bin/sh\n");
        std::fs::set_permissions(&systemctl, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        // The disk floor asks for the podman storage only when podman is installed, so the
        // fixture installs one, and the tests that want none take it away.
        let podman = home.join(".local/bin/podman");
        put(podman.clone(), "#!/bin/sh\n");
        std::fs::set_permissions(&podman, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        // The spend guard needs python3, and a run asks the search path before it asks the clock.
        let python = home.join(".local/bin/python3");
        put(python.clone(), "#!/bin/sh\n");
        std::fs::set_permissions(&python, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        put(
            tree.join("profiles/fx/profile.env"),
            "PROFILE_NAME=\"fx\"\nREPO_PATH=\"${MAINTAINER_REPO_PATH:-$HOME/.local/state/fx-maint/checkout}\"\nREPO_ORIGIN=\"${MAINTAINER_REPO_ORIGIN:-}\"\nREPO_SLUG=\"fx/repo\"\nMAINTAINER_NAME=\"Fixture Maintainer\"\nGH_ACCOUNT=\"fxacct\"\nSTATE_DIR=\"${MAINTAINER_STATE_DIR:-$HOME/.local/state/fx-maint}\"\nHELPER=\"$HOME/.local/bin/maintainer\"\nTASKS=\"review issues\"\nMODEL_review=\"opus\"\nMODEL_issues=\"opus\"\nMIN_HOURS_review=6\nMIN_HOURS_issues=36\nPOST=\"${MAINTAINER_POST:-on}\"\nPROSE_STYLE=\"${MAINTAINER_PROSE_STYLE:-stop-slop}\"\nBACKEND=\"${MAINTAINER_BACKEND:-claude}\"\nCLAIM_LABEL=\"\"\nPROD_GLOBS=\"bin/* lib/*\"\nCOST_RUN_MAX_USD=25\nCOST_DAY_MAX_USD=200\nCOST_MONTH_MAX_USD=2000\n",
        );
        put(
            tree.join("profiles/fx/prompts/common-preamble.md"),
            "COMMON-PREAMBLE for fx\nsecond preamble line\n",
        );
        put(tree.join("profiles/fx/prompts/review.md"), "TASK review body\n");
        put(tree.join("profiles/fx/prompts/issues.md"), "TASK issues body\n");
        let env: BTreeMap<String, String> = [
            ("HOME", home.to_string_lossy().into_owned()),
            ("PATH", "/usr/bin:/bin".to_string()),
            ("LC_ALL", "C".to_string()),
            ("TZ", "UTC".to_string()),
            ("USER", "fixture-user".to_string()),
            ("TMPDIR", root.join("tmp").to_string_lossy().into_owned()),
            ("MAINTAINER_GH_BACKOFF", "0".to_string()),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect();
        Self {
            root,
            home,
            state,
            tree,
            world: World::new(),
            env,
            backend: FakeBackend {
                rehearsal: true,
                wall: None,
                allowed: None,
                check: Ok(()),
                refuse_plan: None,
                notes: Vec::new(),
                stage_env: Vec::new(),
                stage_cwd: None,
                seen: Arc::new(Mutex::new(Vec::new())),
            },
            lock_fails: false,
            slot_fails: None,
            paths: Arc::new(Mutex::new(Vec::new())),
            lock_fd: Arc::new(Mutex::new(None)),
            slots: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn profile_add(&self, line: &str) {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(self.tree.join("profiles/fx/profile.env"))
            .unwrap();
        writeln!(file, "{line}").unwrap();
    }

    fn set(&mut self, name: &str, value: &str) {
        self.env.insert(name.to_string(), value.to_string());
    }

    fn logs(&self) -> PathBuf {
        self.state.join("logs")
    }

    fn log(&self) -> PathBuf {
        self.logs().join(format!("{RUN_ID}.log"))
    }

    fn read_log(&self) -> String {
        std::fs::read_to_string(self.log())
            .unwrap_or_else(|e| panic!("no log {}: {e}", self.log().display()))
    }

    fn last_ran(&self, task: &str, seconds_ago: i64) {
        let dir = self.state.join("state");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("last-{task}.json"));
        std::fs::write(&file, "{}\n").unwrap();
        let when = std::time::UNIX_EPOCH
            + Duration::from_secs(u64::try_from(EPOCH - seconds_ago).unwrap());
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(when).unwrap();
    }

    fn leak(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("before {TOKEN} after\n")).unwrap();
    }

    fn run(&self, args: &[&str]) -> Out {
        let invocation = Invocation {
            argv0: self.tree.join("lib/run.sh").into_os_string(),
            exe: PathBuf::from("/nonexistent/run"),
            args: args.iter().map(|a| (*a).to_string()).collect(),
            cwd: self.root.clone(),
            env: Env::from_pairs(self.env.clone()),
        };
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let world = Arc::clone(&self.world);
        let backend = self.backend.clone();
        let paths = Arc::clone(&self.paths);
        let adapters = move |path: &std::ffi::OsStr, _locale: Option<String>| {
            paths.lock().unwrap().push(path.to_string_lossy().into_owned());
            Adapters { proc: world.clone(), pipe: world.clone() }
        };
        let pick = move |name: &str| -> Option<Box<dyn Backend>> {
            (name == "claude").then(|| Box::new(backend.clone()) as Box<dyn Backend>)
        };
        let fails = self.lock_fails;
        let lock_fd = Arc::clone(&self.lock_fd);
        let open_lock = move |path: &Path| -> Result<RunLock, LockOpenError> {
            if fails {
                return Err(LockOpenError::Open("Is a directory".to_string()));
            }
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(path)
                .map_err(|error| LockOpenError::Open(error.to_string()))?;
            *lock_fd.lock().unwrap() =
                Some((std::os::fd::AsRawFd::as_raw_fd(&file), path.canonicalize().unwrap()));
            Ok(RunLock::from_file(file))
        };
        let slot_error = self.slot_fails.clone();
        let slots = Arc::clone(&self.slots);
        let open_slot = move |path: &Path| -> Result<RunLock, LockOpenError> {
            if let Some(error) = &slot_error {
                return Err(error.clone());
            }
            let held_before = slots
                .lock()
                .unwrap()
                .iter()
                .filter(|open| {
                    std::fs::read_link(format!("/proc/self/fd/{}", open.fd)).ok().as_deref()
                        == Some(open.path.as_path())
                })
                .count();
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(path)
                .map_err(|error| LockOpenError::Open(error.to_string()))?;
            slots.lock().unwrap().push(SlotOpen {
                fd: std::os::fd::AsRawFd::as_raw_fd(&file),
                path: path.canonicalize().unwrap(),
                held_before,
            });
            Ok(RunLock::from_file(file))
        };
        let rc = {
            let mut services = Services {
                out: &mut out,
                err: &mut err,
                adapters: &adapters,
                backend: &pick,
                open_lock: &open_lock,
                open_slot: &open_slot,
            };
            mx_run::run(&invocation, &mut services)
        };
        Out {
            rc,
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).into_owned(),
        }
    }

    fn keys(&self) -> Vec<String> {
        self.world.calls().into_iter().map(|c| c.key).collect()
    }

    fn calls_of(&self, key: &str) -> Vec<Call> {
        self.world.calls().into_iter().filter(|c| c.key == key).collect()
    }

    fn helper_args(&self, verb: &str) -> Vec<Vec<String>> {
        self.calls_of(&format!("maintainer {verb}"))
            .into_iter()
            .map(|c| c.argv[1..].to_vec())
            .collect()
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.root));
    }
}

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_string()).collect()
}

// ----- a clean pass -----------------------------------------------------------------------

#[test]
fn a_clean_pass_makes_its_calls_in_the_order_of_the_bash_and_exits_zero() {
    let _turn = serial();
    let fx = Fx::new("clean");
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(out.stdout, "");
    assert_eq!(out.stderr, "");
    assert_eq!(
        fx.keys(),
        [
            "date +%Y-%m-%dT%H-%M",
            "date -Is",
            // The overdue check asks for a user session right after the header (magent#335).
            "systemctl env",
            // The deadline the profile lock and the host slot share, read before the lock.
            "date +%s",
            "flock 9",
            // The spend guard is asked with the clock, before the lease and before GitHub.
            "date +%s",
            "python3 check",
            "maintainer run-lease",
            // The host slot after the lease, then the disk floor of the state directory, the
            // podman storage and the temporary directory (magent#361).
            "flock 8",
            "df",
            "df",
            "df",
            "gh auth switch",
            "gh api user",
            "gh auth token",
            "gh api user",
            "maintainer start",
            "maintainer run-lease",
            "date -Is",
            "claude",
            "date +%s",
            "python3 suspect",
            "maintainer finish",
            "maintainer digest",
            "loginctl show-user",
            "loginctl show-session",
            "id -u",
            "notify-send",
            "date -Is",
            "maintainer run-lease",
        ]
    );
}

#[test]
fn the_helper_is_called_with_the_arguments_of_the_bash() {
    let _turn = serial();
    let fx = Fx::new("helper");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let pid = std::process::id().to_string();
    assert_eq!(
        fx.helper_args("run-lease"),
        vec![
            vec!["run-lease".to_string(), "review".to_string(), pid.clone()],
            vec!["run-lease".to_string(), "review".to_string(), pid, RUN_ID.to_string()],
            strings(&["run-lease", "--clear"]),
        ]
    );
    assert_eq!(fx.helper_args("start"), vec![strings(&["start", "review"])]);
    assert_eq!(fx.helper_args("finish"), vec![strings(&["finish", RUN_ID])]);
    assert_eq!(fx.helper_args("digest"), vec![strings(&["digest", RUN_ID, "--compact"])]);
}

#[test]
fn gh_is_called_with_the_arguments_of_the_bash() {
    let _turn = serial();
    let fx = Fx::new("gh");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let argv: Vec<Vec<String>> = fx
        .world
        .calls()
        .into_iter()
        .filter(|c| c.argv[0] == "gh")
        .map(|c| c.argv[1..].to_vec())
        .collect();
    assert_eq!(
        argv,
        vec![
            strings(&["auth", "switch", "--hostname", "github.com", "--user", "fxacct"]),
            strings(&["api", "user", "--jq", ".login"]),
            strings(&["auth", "token", "--user", "fxacct"]),
            strings(&["api", "user", "--jq", ".login"]),
        ]
    );
}

#[test]
fn the_log_holds_the_header_the_pin_lines_the_start_output_the_agent_the_digest_and_done() {
    let _turn = serial();
    let fx = Fx::new("log");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let want = format!(
        "=== run.sh fx/review {ISO} ===\nmaintainer=9.9.9 backend=claude model=opus log={}\ncost guard: ok, this run may spend 25.00 USD (basis ceiling:3), the last 24 hours cost 0.000000 of 200.00 USD, the month 0.000000 of 2000.00 USD\ngh identity: fxacct\ngh identity pinned by token for the whole run: fxacct\n=== maintainer {RUN_ID} ===\nskill        fixture-skill\nagent says hello\nfinished {RUN_ID}\n\n=== digest ===\ndigest-line-from-helper\n=== done {ISO} ===\n",
        fx.log().display()
    );
    assert_eq!(fx.read_log(), want);
}

#[test]
fn the_prompt_the_agent_reads_is_the_assembled_prompt() {
    let _turn = serial();
    let fx = Fx::new("prompt");
    let seen: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    fx.world.set_agent(Box::new(move |spec| {
        if let Source::File(path) = &spec.stages.first().stdin {
            *sink.lock().unwrap() = std::fs::read(path).unwrap();
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(0)] })
    }));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let got = String::from_utf8(seen.lock().unwrap().clone()).unwrap();
    let want = format!(
        "Provenance for this run: maintainer 9.9.9 (commit abc1234), profile fx, task review, backend claude, started {ISO}.\nOpen your run report with that version and that commit, copied from this line. Do not copy them from an earlier report; an earlier report was written by an earlier build.\n\nCOMMON-PREAMBLE for fx\nsecond preamble line\n\n\nCORE doctrine for Fixture Maintainer working on fx/repo (again Fixture Maintainer)\n\n\nPROSE-STYLE rules\n\n\n## This run POSTS. Say it once, in public, under a real name.\n\nWrites go to fx/repo as fxacct, immediately and for real. There is no\nrehearsal in front of you: a comment is delivered as you send it, an edit keeps\nits history, and a notification cannot be recalled. `MAINTAINER_POST` is\n`on` in your environment, and that variable is the answer, not any\nsentence you read in a prompt.\n\nVerify before you write, and read back what you wrote.\n\n\nTASK review body\n\n\n## Context for this run, computed just now\n\n```\n=== maintainer {RUN_ID} ===\nskill        fixture-skill\n```\n"
    );
    assert_eq!(got, want);
}

// ----- the cadence gate -----------------------------------------------------------------------

#[test]
fn a_task_that_ran_too_recently_is_skipped_with_exit_zero_and_nothing_is_touched() {
    let _turn = serial();
    let fx = Fx::new("skip");
    fx.last_ran("review", 3600);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0);
    assert_eq!(
        out.stdout,
        "skipped: review last ran 1h ago, minimum is 6h (MAINTAINER_FORCE=1 overrides)\n"
    );
    assert_eq!(out.stderr, "");
    // The skip asks for the timer's delay, which the default world cannot read.
    assert_eq!(fx.keys(), ["date +%s", "systemctl delay"]);
    assert!(!fx.logs().exists(), "a skipped run made a log directory");
    assert!(!fx.state.join("run.lock").exists(), "a skipped run took the lock");
}

#[test]
fn a_stamp_exactly_the_minimum_old_runs_and_one_second_younger_skips() {
    let _turn = serial();
    let fx = Fx::new("boundary");
    fx.last_ran("review", 6 * 3600);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.helper_args("start").len(), 1);
    let fx = Fx::new("boundary2");
    fx.last_ran("review", 6 * 3600 - 1);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(
        out.stdout,
        "skipped: review last ran 5h ago, minimum is 6h (MAINTAINER_FORCE=1 overrides)\n"
    );
    assert!(fx.helper_args("start").is_empty());
}

#[test]
fn a_skip_asks_the_timer_for_its_delay_and_runs_when_the_age_is_inside_it() {
    let _turn = serial();
    // 6 h minimum, 5 min delay: a success 5h56m ago is 4 min short and runs, 5h54m is 6 short and skips.
    let fx = Fx::new("gate-delay-inside");
    fx.world.fix("systemctl delay", reply(0, "RandomizedDelayUSec=5min\n"));
    fx.last_ran("review", 6 * 3600 - 240);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.helper_args("start").len(), 1);
    assert!(!fx.state.join("state/checked-review.json").exists());
    let asked = &fx.calls_of("systemctl delay")[0].argv;
    assert_eq!(
        asked[..],
        strings(&[
            "systemctl",
            "--user",
            "show",
            "--timestamp=unix",
            "maintainer@fx-review.timer",
            "-p",
            "RandomizedDelayUSec",
            "-p",
            "AccuracyUSec"
        ])[..]
    );
    let fx = Fx::new("gate-delay-outside");
    fx.world.fix("systemctl delay", reply(0, "RandomizedDelayUSec=5min\n"));
    fx.last_ran("review", 6 * 3600 - 301);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(
        out.stdout,
        "skipped: review last ran 5h ago, minimum is 6h (MAINTAINER_FORCE=1 overrides)\n"
    );
    assert!(fx.helper_args("start").is_empty());
    // Exactly the delay short is on the line, and the line runs.
    let fx = Fx::new("gate-delay-edge");
    fx.world.fix("systemctl delay", reply(0, "RandomizedDelayUSec=5min\n"));
    fx.last_ran("review", 6 * 3600 - 300);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.helper_args("start").len(), 1);
}

#[test]
fn a_delay_that_cannot_be_read_or_has_no_time_leaves_the_gate_as_it_was() {
    let _turn = serial();
    for reply_text in [
        reply(1, ""),
        reply(0, "RandomizedDelayUSec=infinity\n"),
        reply(0, "nonsense\n"),
        reply(0, "RandomizedDelayUSec=0\n"),
    ] {
        let fx = Fx::new("gate-delay-unreadable");
        fx.world.fix("systemctl delay", reply_text.clone());
        fx.last_ran("review", 6 * 3600 - 1);
        let out = fx.run(&["fx", "review"]);
        assert!(out.stdout.starts_with("skipped: review last ran 5h ago"), "{reply_text:?}");
    }
}

#[test]
fn a_run_the_hour_test_lets_through_never_asks_the_timer() {
    let _turn = serial();
    let fx = Fx::new("gate-delay-not-asked");
    fx.last_ran("review", 6 * 3600);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.calls_of("systemctl delay").is_empty());
}

#[test]
fn a_skip_writes_checked_and_leaves_last_alone_and_the_second_gate_does_the_same() {
    let _turn = serial();
    let fx = Fx::new("gate-checked");
    fx.last_ran("review", 3600);
    let last_before = mtime_of(&fx.state.join("state/last-review.json"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let checked = fx.state.join("state/checked-review.json");
    assert_eq!(
        std::fs::read_to_string(&checked).unwrap(),
        "{\"task\": \"review\", \"skipped\": \"cadence\"}\n"
    );
    assert_eq!(mtime_of(&checked), EPOCH, "the record carries the clock the gate used");
    assert_eq!(mtime_of(&fx.state.join("state/last-review.json")), last_before);
    let leftovers: Vec<_> = std::fs::read_dir(fx.state.join("state"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| {
            std::path::Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("tmp"))
        })
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    // The gate after the lock writes it too.
    let fx = Fx::new("gate-checked-second");
    fx.last_ran("review", 72_000);
    let stamp = fx.state.join("state/last-review.json");
    fx.world.on_call(
        "flock 9",
        Box::new(move || {
            let now = std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(EPOCH).unwrap());
            std::fs::File::options().write(true).open(&stamp).unwrap().set_modified(now).unwrap();
        }),
    );
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.state.join("state/checked-review.json").exists());
    // A run that starts writes none.
    let fx = Fx::new("gate-checked-none");
    fx.last_ran("review", 6 * 3600);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(!fx.state.join("state/checked-review.json").exists());
}

#[test]
fn force_set_to_one_overrides_the_gate_and_the_helper_never_sees_it() {
    let _turn = serial();
    let mut fx = Fx::new("force");
    fx.last_ran("review", 60);
    fx.set("MAINTAINER_FORCE", "1");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    for call in fx.world.calls() {
        assert!(!call.env.contains_key("MAINTAINER_FORCE"), "{} saw MAINTAINER_FORCE", call.key);
    }
}

#[test]
fn force_set_to_anything_but_one_does_not_force() {
    let _turn = serial();
    for value in ["true", "0", "yes", ""] {
        let mut fx = Fx::new("force-other");
        fx.last_ran("review", 60);
        fx.set("MAINTAINER_FORCE", value);
        let out = fx.run(&["fx", "review"]);
        assert!(out.stdout.starts_with("skipped: review"), "{value}: {}", out.stdout);
    }
}

#[test]
fn the_gate_is_read_again_after_the_lock_and_a_stamp_promoted_meanwhile_skips() {
    let _turn = serial();
    let fx = Fx::new("second-gate");
    fx.last_ran("review", 72_000);
    // The run ahead of this one promotes the stamp while this one waits for flock.
    let stamp = fx.state.join("state/last-review.json");
    fx.world.on_call(
        "flock 9",
        Box::new(move || {
            let now = std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(EPOCH).unwrap());
            std::fs::File::options().write(true).open(&stamp).unwrap().set_modified(now).unwrap();
        }),
    );
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "skipped: review last ran 0h ago, minimum is 6h, after waiting for the lock (MAINTAINER_FORCE=1 overrides)\n"
    );
    assert_eq!(out.stderr, "");
    assert!(fx.helper_args("start").is_empty());
    assert!(fx.calls_of("gh api user").is_empty());
    assert!(fx.state.join("run.lock").exists(), "the lock was opened before the second gate");
}

// Plan decision D11: a minimum that is not a number refuses where the bash fell open.
#[test]
fn a_minimum_that_is_not_a_number_refuses_with_exit_64_plan_decision_d11() {
    let _turn = serial();
    let fx = Fx::new("d11");
    fx.profile_add("MIN_HOURS_review=soon");
    fx.last_ran("review", 3600);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 64);
    assert_eq!(out.stdout, "");
    assert!(
        out.stderr.contains("MIN_HOURS_review='soon' is not a whole number of hours"),
        "{}",
        out.stderr
    );
    assert!(fx.helper_args("start").is_empty());
}

// Plan decision D12: a stamp from the future does not skip the run.
#[test]
fn a_stamp_from_the_future_does_not_skip_the_run_plan_decision_d12() {
    let _turn = serial();
    let fx = Fx::new("d12");
    fx.last_ran("review", -36_000);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(out.stdout, "");
    assert_eq!(fx.helper_args("start").len(), 1);
}

#[test]
fn a_preview_does_not_consult_the_gate_or_the_clock() {
    let _turn = serial();
    let fx = Fx::new("preview-gate");
    fx.last_ran("review", 60);
    let out = fx.run(&["--show-prompt", "fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert!(!fx.keys().contains(&"date +%s".to_string()));
}

// ----- the identity ------------------------------------------------------------------------------

#[test]
fn a_different_account_exits_1_on_the_first_answer_with_no_retry_and_no_token_call() {
    let _turn = serial();
    let fx = Fx::new("wrong");
    fx.world.fix("gh api user", reply(0, "someone-else\n"));
    let out = fx.run(&["fx", "review"]);
    let msg = format!(
        "gh is authenticated as 'someone-else', not fxacct; refusing to run. See {}/{STAMP}-review.log",
        fx.logs().display()
    );
    assert_eq!(out.rc, 1);
    assert_eq!(out.stderr, format!("{msg}\n"));
    assert_eq!(fx.calls_of("gh api user").len(), 1);
    assert!(fx.calls_of("gh auth token").is_empty());
    assert!(fx.helper_args("start").is_empty());
    let failed = fx.helper_args("failed");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0][..3], strings(&["failed", "review", &msg])[..]);
}

#[test]
fn the_login_is_compared_without_regard_to_case_and_logged_as_github_spelled_it() {
    let _turn = serial();
    let fx = Fx::new("case");
    fx.world.fix("gh api user", reply(0, "FXAcct\n"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.read_log().contains("gh identity: FXAcct\n"));
}

#[test]
fn an_http_401_exits_1_at_once_with_the_relogin_text_and_the_error_body_in_the_log() {
    let _turn = serial();
    let fx = Fx::new("401");
    fx.world.fix(
        "gh api user",
        Reply {
            rc: 1,
            out: "{\"message\": \"Bad credentials\"}\n".to_string(),
            err: "gh: Bad credentials (HTTP 401)\n".to_string(),
        },
    );
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr
            .starts_with("GitHub rejected the stored token for fxacct (HTTP 401), so nothing ran."),
        "{}",
        out.stderr
    );
    assert_eq!(fx.calls_of("gh api user").len(), 1);
    let log = std::fs::read_to_string(fx.logs().join(format!("{STAMP}-review.log"))).unwrap();
    assert!(
        log.contains("gh: Bad credentials (HTTP 401)\n{\"message\": \"Bad credentials\"}\n"),
        "{log}"
    );
}

#[test]
fn an_outage_is_tried_three_times_sleeping_backoff_times_the_attempt_and_exits_75() {
    let _turn = serial();
    let mut fx = Fx::new("outage");
    fx.set("MAINTAINER_GH_BACKOFF", "7");
    fx.world.fix("gh api user", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(out.stderr.starts_with("gh could not reach GitHub in 3 tries"), "{}", out.stderr);
    assert_eq!(fx.calls_of("gh api user").len(), 3);
    let sleeps: Vec<String> = fx.calls_of("sleep").into_iter().map(|c| c.argv[1].clone()).collect();
    assert_eq!(sleeps, ["7", "14"]);
    let log = std::fs::read_to_string(fx.logs().join(format!("{STAMP}-review.log"))).unwrap();
    assert!(log.contains("gh api user gave no answer (try 1 of 3); retrying\n"));
    assert!(log.contains("gh api user gave no answer (try 2 of 3); retrying\n"));
    assert!(!log.contains("try 3 of 3"));
}

#[test]
fn a_zero_backoff_never_calls_sleep() {
    let _turn = serial();
    let fx = Fx::new("nosleep");
    fx.world.fix("gh api user", reply(1, ""));
    assert_eq!(fx.run(&["fx", "review"]).rc, 75);
    assert!(fx.calls_of("sleep").is_empty());
}

#[test]
fn a_second_answer_that_names_the_account_is_accepted() {
    let _turn = serial();
    let fx = Fx::new("retry-ok");
    fx.world.queue("gh api user", vec![reply(1, ""), reply(0, "fxacct\n"), reply(0, "fxacct\n")]);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.calls_of("gh api user").len(), 3);
}

#[test]
fn a_tries_setting_that_is_not_a_number_is_refused_plan_decision_p2a_x1() {
    let _turn = serial();
    let mut fx = Fx::new("tries");
    fx.set("MAINTAINER_GH_TRIES", "many");
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 64);
    assert!(out.stderr.contains("GH_TRIES='many' is not a whole number"), "{}", out.stderr);
    // It refuses next to the cadence minimum, before the lock, the lease and gh.
    let keys = fx.keys();
    assert!(
        !keys
            .iter()
            .any(|k| k.starts_with("flock") || k.starts_with("maintainer") || k.starts_with("gh")),
        "{keys:?}"
    );
}

#[test]
fn a_token_that_cannot_be_pinned_exits_1_and_the_run_never_starts() {
    let _turn = serial();
    let fx = Fx::new("notoken");
    fx.world.fix("gh auth token", reply(0, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(out.stderr.starts_with("could not pin a token for fxacct"), "{}", out.stderr);
    assert!(fx.helper_args("start").is_empty());
}

#[test]
fn a_pinned_token_that_resolves_to_another_account_exits_1_and_scrubs() {
    let _turn = serial();
    let fx = Fx::new("pinned-wrong");
    fx.world.queue("gh api user", vec![reply(0, "fxacct\n"), reply(0, "someone-else\n")]);
    Fx::leak(&fx.state.join("leak.txt"));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.starts_with("the pinned token resolves to 'someone-else', not fxacct"),
        "{}",
        out.stderr
    );
    let leaked = std::fs::read_to_string(fx.state.join("leak.txt")).unwrap();
    assert_eq!(leaked, format!("before {MASK} after\n"));
}

#[test]
fn a_pinned_token_that_gh_cannot_resolve_exits_75_and_names_the_gh_status() {
    let _turn = serial();
    let fx = Fx::new("pinned-error");
    fx.world.queue("gh api user", vec![reply(0, "fxacct\n"), reply(3, "")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(out.stderr.contains("(gh exited 3)"), "{}", out.stderr);
}

// Plan decision D13: a GH_TOKEN inherited from the caller never reaches a call before the pin.
#[test]
fn an_inherited_gh_token_reaches_no_call_plan_decision_d13() {
    let _turn = serial();
    let mut fx = Fx::new("d13");
    fx.set("GH_TOKEN", "caller-token-value");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let calls = fx.world.calls();
    let pin_at = calls.iter().position(|c| c.key == "gh auth token").unwrap();
    for call in &calls[..=pin_at] {
        assert!(!call.env.contains_key("GH_TOKEN"), "{} saw an inherited GH_TOKEN", call.key);
    }
    for call in &calls[pin_at + 1..] {
        if call.key == "date -Is" || call.key.starts_with("date") {
            continue;
        }
        assert_eq!(call.env.get("GH_TOKEN").map(String::as_str), Some(TOKEN), "{}", call.key);
    }
}

#[test]
fn gh_token_is_pinned_for_the_helper_and_the_agent_and_github_token_is_gone() {
    let _turn = serial();
    let mut fx = Fx::new("pin-env");
    fx.set("GITHUB_TOKEN", "other-token");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    // Decision D22: an inherited GITHUB_TOKEN reaches no call before the pin either.
    let calls = fx.world.calls();
    let pin_at = calls.iter().position(|c| c.key == "gh auth token").unwrap();
    for call in &calls[..=pin_at] {
        assert!(
            !call.env.contains_key("GITHUB_TOKEN"),
            "{} saw an inherited GITHUB_TOKEN",
            call.key
        );
    }
    for key in ["maintainer start", "claude", "maintainer finish"] {
        let call = fx.calls_of(key).remove(0);
        assert_eq!(call.env.get("GH_TOKEN").map(String::as_str), Some(TOKEN), "{key}");
        assert!(!call.env.contains_key("GITHUB_TOKEN"), "{key} saw GITHUB_TOKEN");
    }
}

// Plan decision D15: a token the scrub cannot remove stops the run.
#[test]
fn a_pinned_token_under_16_characters_refuses_the_run_plan_decision_d15() {
    let _turn = serial();
    let fx = Fx::new("d15");
    fx.world.fix("gh auth token", reply(0, "shorttoken\n"));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(out.stderr.contains("shorter than 16 characters"), "{}", out.stderr);
    assert!(!out.stderr.contains("shorttoken"), "the alert printed the token");
    assert!(fx.helper_args("start").is_empty());
    assert!(fx.calls_of("claude").is_empty());
}

// ----- the exit scrub ------------------------------------------------------------------------------------

#[test]
fn on_success_the_token_is_removed_from_state_files_and_the_session_directory_and_the_log_says_so()
{
    let _turn = serial();
    let fx = Fx::new("scrub");
    Fx::leak(&fx.state.join("leak.txt"));
    let session = fx
        .home
        .join(".claude/projects")
        .join(fx.state.join("checkout").to_string_lossy().replace(['/', '.'], "-"));
    Fx::leak(&session.join("session.jsonl"));
    let elsewhere = fx.home.join("elsewhere/leak.txt");
    Fx::leak(&elsewhere);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let masked = format!("before {MASK} after\n");
    assert_eq!(std::fs::read_to_string(fx.state.join("leak.txt")).unwrap(), masked);
    assert_eq!(std::fs::read_to_string(session.join("session.jsonl")).unwrap(), masked);
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), format!("before {TOKEN} after\n"));
    let log = fx.read_log();
    assert!(
        log.contains(&format!(
            "scrubbed the pinned token from {}",
            fx.state.join("leak.txt").display()
        )),
        "{log}"
    );
}

#[test]
fn a_panic_in_the_pass_still_scrubs_the_token_and_clears_the_lease() {
    let _turn = serial();
    let fx = Fx::new("panic");
    Fx::leak(&fx.state.join("leak.txt"));
    fx.world.set_agent(Box::new(|spec| {
        if let Sink::AppendFile(log) = &spec.stages.first().stdout {
            append(log, &format!("the agent printed {TOKEN}\n"));
        }
        panic!("the agent blew up");
    }));
    let outcome =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fx.run(&["fx", "review"])));
    assert!(outcome.is_err(), "the panic did not propagate");
    assert_eq!(
        std::fs::read_to_string(fx.state.join("leak.txt")).unwrap(),
        format!("before {MASK} after\n")
    );
    let log = std::fs::read_to_string(fx.logs().join(format!("{RUN_ID}.log"))).unwrap();
    assert!(!log.contains(TOKEN), "the token survives in the log");
    assert_eq!(fx.helper_args("run-lease").last().unwrap(), &strings(&["run-lease", "--clear"]));
    assert!(fx.helper_args("finish").is_empty(), "finish ran after the panic");
}

#[test]
fn a_refusal_before_the_token_is_pinned_scrubs_nothing() {
    let _turn = serial();
    let fx = Fx::new("noscrub");
    fx.world.fix("gh api user", reply(0, "someone-else\n"));
    Fx::leak(&fx.state.join("leak.txt"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 1);
    assert_eq!(
        std::fs::read_to_string(fx.state.join("leak.txt")).unwrap(),
        format!("before {TOKEN} after\n")
    );
}

#[test]
fn the_exit_trap_keeps_the_status_the_run_was_exiting_with() {
    let _turn = serial();
    let fx = Fx::new("trap-status");
    fx.world.fix("maintainer finish", reply(1, ""));
    assert_eq!(fx.run(&["fx", "review"]).rc, 1);
    assert_eq!(fx.calls_of("maintainer run-lease").len(), 3, "the lease was cleared once");
}

#[test]
fn a_binary_file_holding_the_token_is_left_alone_and_reported() {
    let _turn = serial();
    let fx = Fx::new("binary");
    std::fs::write(fx.state.join("disk.img"), format!("bin\0{TOKEN}\0")).unwrap();
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(
        std::fs::read(fx.state.join("disk.img")).unwrap(),
        format!("bin\0{TOKEN}\0").into_bytes()
    );
    assert!(fx.read_log().contains("disk.img  BINARY, not modified: rotate the secret"));
}

// ----- the lease and the lock --------------------------------------------------------------------------------

#[test]
fn the_lease_is_written_before_the_identity_is_asked_and_cleared_once_on_an_early_refusal() {
    let _turn = serial();
    let fx = Fx::new("lease-order");
    fx.world.fix("gh api user", reply(0, "someone-else\n"));
    fx.run(&["fx", "review"]);
    let keys = fx.keys();
    let lease = keys.iter().position(|k| k == "maintainer run-lease").unwrap();
    let first_gh = keys.iter().position(|k| k == "gh auth switch").unwrap();
    assert!(lease < first_gh, "{keys:?}");
    assert_eq!(fx.calls_of("maintainer run-lease").len(), 2);
    assert_eq!(fx.helper_args("run-lease").last().unwrap(), &strings(&["run-lease", "--clear"]));
}

#[test]
fn a_failing_lease_write_is_logged_twice_and_never_stops_the_run() {
    let _turn = serial();
    let fx = Fx::new("lease-fail");
    fx.world.fix("maintainer run-lease", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0);
    let log = fx.read_log();
    assert!(
        log.contains("run-lease: could not write leases/run.json; the run goes on without it\n")
    );
    assert!(log.contains("run-lease: could not add the run id to leases/run.json\n"));
}

#[test]
fn a_held_lock_exits_75_with_a_low_urgency_toast_and_a_recorded_marker() {
    let _turn = serial();
    let fx = Fx::new("held");
    fx.world.fix("flock 9", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    let msg = "another run held the lock for over 3600s, so this one never started";
    assert_eq!(out.rc, 75);
    assert_eq!(out.stderr, format!("{msg}\n"));
    assert_eq!(fx.calls_of("flock 9")[0].argv, strings(&["flock", "-w", "3600", "9"]));
    let toast = fx.calls_of("notify-send").remove(0);
    assert_eq!(toast.argv[1..5], strings(&["-u", "low", "-a", "maintainer"])[..]);
    assert_eq!(toast.argv[5], "maintainer · fx review · will retry");
    assert!(toast.argv[6].starts_with("Another run held the shared tree for over 3600s.\nfix  maintainer status, then wait or kill it\nlog  "));
    assert!(fx.calls_of("gh api user").is_empty());
}

#[test]
fn flock_failures_other_than_contention_exit_1() {
    let _turn = serial();
    let fx = Fx::new("flock-other");
    fx.world.fix("flock 9", reply(2, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.contains(
            "flock failed to acquire the run lock (exit 2); check flock and the run.lock file"
        ),
        "{}",
        out.stderr
    );
    let fx = Fx::new("flock-64");
    fx.world.fix("flock 9", reply(64, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(out.stderr.contains("flock rejected MAINTAINER_LOCK_WAIT=3600"), "{}", out.stderr);
}

#[test]
fn lock_wait_from_the_environment_is_passed_to_flock() {
    let _turn = serial();
    let mut fx = Fx::new("lock-wait");
    fx.set("MAINTAINER_LOCK_WAIT", "5");
    fx.world.fix("flock 9", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.stderr, "another run held the lock for over 5s, so this one never started\n");
    assert_eq!(fx.calls_of("flock 9")[0].argv, strings(&["flock", "-w", "5", "9"]));
}

// Plan decision D10: a lock file that cannot be opened is its own refusal.
#[test]
fn a_lock_file_that_cannot_be_opened_is_its_own_refusal_plan_decision_d10() {
    let _turn = serial();
    let mut fx = Fx::new("d10");
    fx.lock_fails = true;
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(out.stderr.contains("could not open the run lock"), "{}", out.stderr);
    assert!(out.stderr.contains("Is a directory"), "{}", out.stderr);
    assert!(!out.stderr.contains("held the lock"), "{}", out.stderr);
    assert!(fx.calls_of("flock 9").is_empty(), "flock was asked for a lock that never opened");
}

#[test]
fn a_preview_takes_no_lock_asks_nothing_of_gh_and_leaves_no_file() {
    let _turn = serial();
    let fx = Fx::new("preview");
    let out = fx.run(&["--show-prompt", "fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(out.stderr, "");
    assert!(out.stdout.starts_with("Provenance for this run: maintainer 9.9.9 (commit abc1234), profile fx, task review, backend claude, started"));
    assert!(
        out.stdout.ends_with(
            "(preview only: no refresh ran, so nothing here reflects the tracker)\n```\n"
        )
    );
    assert!(!fx.state.join("run.lock").exists());
    assert!(!fx.logs().exists());
    let keys = fx.keys();
    assert!(
        !keys.iter().any(|k| {
            k.starts_with("gh")
                || k.starts_with("maintainer")
                || k.starts_with("python3")
                || k.starts_with("flock")
        }),
        "{keys:?}"
    );
    let left: Vec<_> = std::fs::read_dir(fx.root.join("tmp")).unwrap().collect();
    assert!(left.is_empty(), "a preview left {} files in TMPDIR", left.len());
}

// ----- the run id, the log ----------------------------------------------------------------------------------------

#[test]
fn a_run_id_different_from_the_start_time_name_renames_the_log_and_keeps_its_lines() {
    let _turn = serial();
    let fx = Fx::new("rename");
    fx.world.fix(
        "maintainer start",
        reply(0, "=== maintainer 2026-02-02T02-02-review ===\nskill        x\n"),
    );
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let new = fx.logs().join("2026-02-02T02-02-review.log");
    assert!(!fx.logs().join(format!("{STAMP}-review.log")).exists());
    let log = std::fs::read_to_string(&new).unwrap();
    assert!(log.starts_with(&format!("=== run.sh fx/review {ISO} ===\n")), "{log}");
    assert!(log.contains("log renamed to match run id 2026-02-02T02-02-review\n"));
    assert_eq!(
        fx.helper_args("run-lease")[1],
        vec![
            "run-lease".to_string(),
            "review".to_string(),
            std::process::id().to_string(),
            "2026-02-02T02-02-review".to_string()
        ]
    );
}

#[test]
fn an_existing_log_under_the_run_id_is_never_replaced_the_lines_are_appended_to_it() {
    let _turn = serial();
    let fx = Fx::new("fold");
    std::fs::create_dir_all(fx.logs()).unwrap();
    std::fs::write(fx.logs().join("2026-02-02T02-02-review.log"), "an earlier run wrote this\n")
        .unwrap();
    fx.world.fix("maintainer start", reply(0, "=== maintainer 2026-02-02T02-02-review ===\n"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let log = std::fs::read_to_string(fx.logs().join("2026-02-02T02-02-review.log")).unwrap();
    assert!(log.starts_with("an earlier run wrote this\n=== run.sh fx/review"), "{log}");
    assert!(!fx.logs().join(format!("{STAMP}-review.log")).exists());
}

#[test]
fn a_failed_fold_keeps_the_pre_lock_log_because_its_lines_were_not_appended() {
    let _turn = serial();
    let fx = Fx::new("fold-fails");
    std::fs::create_dir_all(fx.logs().join("2026-02-02T02-02-review.log")).unwrap();
    fx.world.fix("maintainer start", reply(0, "=== maintainer 2026-02-02T02-02-review ===\n"));
    drop(fx.run(&["fx", "review"]));
    let pre_lock = fx.logs().join(format!("{STAMP}-review.log"));
    assert!(pre_lock.exists(), "pre-lock log was deleted after its append failed");
    let kept = std::fs::read_to_string(&pre_lock).unwrap();
    assert!(kept.starts_with(&format!("=== run.sh fx/review {ISO} ===\n")), "{kept}");
}

#[test]
fn start_output_with_no_header_line_exits_1_naming_the_helper() {
    let _turn = serial();
    let fx = Fx::new("noid");
    fx.world.fix("maintainer start", reply(0, "no header here\n"));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.starts_with(&format!(
            "could not parse a run id from '{}/.local/bin/maintainer start'",
            fx.home.display()
        )),
        "{}",
        out.stderr
    );
    assert!(fx.calls_of("claude").is_empty());
}

#[test]
fn a_failing_start_exits_1_and_keeps_its_output_in_the_log() {
    let _turn = serial();
    let fx = Fx::new("start-fails");
    fx.world.fix(
        "maintainer start",
        Reply {
            rc: 1,
            out: "refresh exploded\n".to_string(),
            err: "and a stderr line\n".to_string(),
        },
    );
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(out.stderr.starts_with("refresh failed, no agent run started. See "), "{}", out.stderr);
    let log = std::fs::read_to_string(fx.logs().join(format!("{STAMP}-review.log"))).unwrap();
    assert!(log.contains("refresh exploded\nand a stderr line\n"), "{log}");
}

// ----- failures of the agent and of finish ------------------------------------------------------------------------------

#[test]
fn a_failed_agent_whose_report_finish_accepts_alerts_once_and_still_exits_zero() {
    let _turn = serial();
    let fx = Fx::new("agent-fails");
    fx.world.set_agent(Box::new(|spec| {
        if let Sink::AppendFile(log) = &spec.stages.first().stdout {
            append(log, "something unknown broke\n");
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(1)] })
    }));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0);
    assert_eq!(
        out.stderr,
        format!("claude exited non-zero for {RUN_ID}. See {}\n", fx.log().display())
    );
    assert_eq!(fx.helper_args("finish").len(), 1);
}

#[test]
fn a_session_limit_stop_is_transient_at_low_urgency_and_a_finished_report_keeps_exit_zero() {
    let _turn = serial();
    let fx = Fx::new("transient");
    fx.world.set_agent(Box::new(|spec| {
        if let Sink::AppendFile(log) = &spec.stages.first().stdout {
            append(log, "You've hit your session limit, resets 10:10pm\n");
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(1)] })
    }));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0);
    assert_eq!(
        out.stderr,
        "the claude backend stopped on something that clears itself (You've hit your session limit, resets 10:10pm); the next slot retries this task\n"
    );
    assert_eq!(fx.calls_of("notify-send").remove(0).argv[2], "low");
}

#[test]
fn a_transient_stop_with_no_report_aborts_with_the_class_and_exits_75() {
    let _turn = serial();
    let fx = Fx::new("transient-no-report");
    fx.world.set_agent(Box::new(|spec| {
        if let Sink::AppendFile(log) = &spec.stages.first().stdout {
            append(log, "You've hit your session limit, resets 10:10pm\n");
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(1)] })
    }));
    fx.world.fix("maintainer finish", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    let why = "You've hit your session limit, resets 10:10pm";
    assert!(
        out.stderr
            .contains(&format!("{RUN_ID} wrote no report: the claude backend stopped on {why}")),
        "{}",
        out.stderr
    );
    let abort = fx.helper_args("abort").remove(0);
    assert_eq!(abort[..2], strings(&["abort", RUN_ID])[..]);
    assert_eq!(
        abort[2],
        format!("no report; transient/session-limit: {why}); the next slot retries this task")
    );
}

#[test]
fn a_cause_only_the_owner_can_clear_is_critical_and_names_the_login_fix() {
    let _turn = serial();
    let fx = Fx::new("human");
    fx.world.set_agent(Box::new(|spec| {
        if let Sink::AppendFile(log) = &spec.stages.first().stdout {
            append(log, "Invalid API key. Fix external API key\n");
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(1)] })
    }));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0);
    let msg = format!(
        "the claude backend stopped on something only you can clear (Invalid API key. Fix external API key), and every slot after this one fails the same way until it is. See {}",
        fx.log().display()
    );
    assert_eq!(out.stderr, format!("{msg}\n"));
    let toast = fx.calls_of("notify-send").remove(0);
    assert_eq!(toast.argv[2], "critical");
    assert!(
        toast.argv[6].contains("fix  claude /login, then: maintainer-doctor"),
        "{}",
        toast.argv[6]
    );
}

// A full disk heals only when somebody frees it, so the shipped table classes it as a cause only
// the owner can clear. A table that flipped it to transient would have every slot retry a run
// that cannot write, and the mx-profile tests alone would not show it to this binary.
#[test]
fn an_agent_that_dies_of_a_full_disk_is_a_cause_only_the_owner_can_clear() {
    let _turn = serial();
    let fx = Fx::new("enospc");
    fx.world.set_agent(Box::new(|spec| {
        if let Sink::AppendFile(log) = &spec.stages.first().stdout {
            append(log, "error: ENOSPC: no space left on device, write\n");
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(1)] })
    }));
    fx.world.fix("maintainer finish", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.contains(
            "the claude backend stopped on something only you can clear (no space left on device"
        ),
        "{}",
        out.stderr
    );
    assert!(!out.stderr.contains("clears itself"), "{}", out.stderr);
    assert_eq!(fx.calls_of("notify-send").remove(0).argv[2], "critical");
}

#[test]
fn a_failed_agent_and_no_report_give_one_alert_and_one_plain_line_and_exit_1() {
    let _turn = serial();
    let fx = Fx::new("both");
    fx.world.set_agent(Box::new(|spec| {
        if let Sink::AppendFile(log) = &spec.stages.first().stdout {
            append(log, "something unknown broke\n");
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(1)] })
    }));
    fx.world.fix("maintainer finish", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    let first = format!("claude exited non-zero for {RUN_ID}. See {}", fx.log().display());
    let second = format!(
        "{RUN_ID} produced no report, and the claude failure above is why. See {}",
        fx.log().display()
    );
    assert_eq!(out.rc, 1);
    assert_eq!(out.stderr, format!("{first}\n{second}\n"));
    assert_eq!(fx.helper_args("failed").len(), 1);
    assert_eq!(fx.calls_of("notify-send").len(), 1);
}

#[test]
fn finish_refusing_an_empty_report_aborts_with_the_classified_cause_and_exits_1() {
    let _turn = serial();
    let fx = Fx::new("no-report");
    fx.world.fix("maintainer finish", reply(1, "error: report is empty\n"));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert_eq!(
        out.stderr,
        format!(
            "{RUN_ID} produced no report; the run is not auditable. See {}\n",
            fx.log().display()
        )
    );
    assert_eq!(fx.helper_args("abort")[0][2], "no report; unclassified: error: report is empty");
    assert!(fx.helper_args("digest").is_empty());
    assert!(!fx.read_log().contains("=== done"));
}

#[test]
fn a_report_finish_calls_a_fixture_is_aborted_with_that_reason_and_alerted_as_refused() {
    let _turn = serial();
    let fx = Fx::new("fixture");
    fx.world.fix("maintainer finish", reply(1, "this is a fixture rather than a report\n"));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert_eq!(
        out.stderr,
        format!(
            "{RUN_ID} wrote a report that finish refused (fixture rather than a report). Read runs/{RUN_ID}.md and {}\n",
            fx.log().display()
        )
    );
    assert_eq!(
        fx.helper_args("abort")[0][2],
        format!("report refused by finish: fixture rather than a report (see runs/{RUN_ID}.md)")
    );
}

#[test]
fn a_backend_that_cannot_make_a_plan_leaves_its_note_in_the_log_and_the_run_goes_to_finish() {
    let _turn = serial();
    let mut fx = Fx::new("plan-refused");
    fx.backend.refuse_plan = Some("prompt too large".to_string());
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0);
    assert!(fx.read_log().contains("prompt too large\n"));
    assert!(fx.calls_of("claude").is_empty());
    assert!(out.stderr.starts_with("claude exited non-zero for "), "{}", out.stderr);
}

#[test]
fn the_agent_runs_in_the_checkout_with_the_plan_environment_over_the_run_environment() {
    let _turn = serial();
    let fx = Fx::new("agent-env");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let agent = fx.calls_of("claude").remove(0);
    assert_eq!(agent.cwd, Some(fx.state.join("checkout")));
    assert_eq!(agent.env.get("PLAN_VAR").map(String::as_str), Some("on"));
    assert_eq!(agent.env.get("BACKEND_EXPORT").map(String::as_str), Some("1"));
    assert_eq!(agent.env.get("MAINTAINER_IN_RUN").map(String::as_str), Some("fx/review"));
    assert_eq!(agent.env.get("MAINTAINER_POST").map(String::as_str), Some("on"));
    let finish = fx.calls_of("maintainer finish").remove(0);
    assert_eq!(finish.cwd, Some(fx.state.join("checkout")));
    assert_eq!(finish.env.get("BACKEND_EXPORT").map(String::as_str), Some("1"));
    assert_eq!(
        agent.stdin.as_ref().map(|p| p.exists()),
        Some(false),
        "the prompt file outlived the run"
    );
}

// ----- the digest and the alert hook ---------------------------------------------------------------------------------------------

#[test]
fn the_digest_becomes_one_normal_toast_titled_with_profile_and_task() {
    let _turn = serial();
    let fx = Fx::new("digest");
    fx.world.fix("maintainer digest", reply(0, "line one\nline two\n"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let toast = fx.calls_of("notify-send").remove(0);
    assert_eq!(
        toast.argv[1..6],
        strings(&["-u", "normal", "-a", "maintainer", "maintainer · fx review"])[..]
    );
    assert_eq!(toast.argv[6], "line one\nline two");
    assert_eq!(toast.env.get("DISPLAY").map(String::as_str), Some(":0"));
    assert_eq!(
        toast.env.get("DBUS_SESSION_BUS_ADDRESS").map(String::as_str),
        Some("unix:path=/run/user/1000/bus")
    );
}

#[test]
fn an_empty_digest_sends_no_toast_and_a_failing_digest_is_dropped() {
    let _turn = serial();
    let fx = Fx::new("digest-empty");
    fx.world.fix("maintainer digest", reply(0, ""));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.calls_of("notify-send").is_empty());
    assert!(!fx.read_log().contains("=== digest ==="));
    let fx = Fx::new("digest-fails");
    fx.world.fix("maintainer digest", reply(1, "half a digest\n"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.calls_of("notify-send").is_empty());
    assert!(!fx.read_log().contains("half a digest"));
}

#[test]
fn notification_off_sends_nothing_and_does_not_ask_loginctl() {
    let _turn = serial();
    let mut fx = Fx::new("notify-off");
    fx.set("MAINTAINER_NOTIFY", "off");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.calls_of("notify-send").is_empty());
    assert!(fx.calls_of("loginctl show-user").is_empty());
}

#[test]
fn the_display_comes_from_loginctl_then_the_caller_then_zero() {
    let _turn = serial();
    let mut fx = Fx::new("display");
    fx.set("DISPLAY", ":7");
    fx.world.fix("loginctl show-session", reply(0, ":9\n"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(
        fx.calls_of("notify-send").remove(0).env.get("DISPLAY").map(String::as_str),
        Some(":9")
    );
    let mut fx = Fx::new("display-env");
    fx.set("DISPLAY", ":7");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(
        fx.calls_of("notify-send").remove(0).env.get("DISPLAY").map(String::as_str),
        Some(":7")
    );
}

#[test]
fn with_user_unset_the_user_name_comes_from_id() {
    let _turn = serial();
    let mut fx = Fx::new("no-user");
    fx.env.remove("USER");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.calls_of("loginctl show-user").remove(0).argv[2], "fixture-user");
}

#[test]
fn the_alert_hook_runs_under_sh_with_the_task_the_log_the_program_and_the_message() {
    let _turn = serial();
    let mut fx = Fx::new("hook");
    fx.set("MAINTAINER_ALERT_CMD", "echo hook");
    fx.world.fix("gh api user", reply(0, "someone-else\n"));
    fx.world.fix("sh", reply(0, "hook-output\n"));
    fx.run(&["fx", "review"]);
    let hook = fx.calls_of("sh").remove(0);
    assert_eq!(hook.argv[..3], strings(&["sh", "-c", "echo hook"])[..]);
    assert_eq!(hook.argv[3], fx.tree.join("lib/run.sh").to_string_lossy());
    assert!(hook.argv[4].starts_with("gh is authenticated as 'someone-else'"));
    assert_eq!(hook.env.get("MAINTAINER_ALERT_TASK").map(String::as_str), Some("fx/review"));
    assert!(hook.env.get("MAINTAINER_ALERT_LOG").is_some_and(|log| log.ends_with("-review.log")));
    let log = std::fs::read_to_string(fx.logs().join(format!("{STAMP}-review.log"))).unwrap();
    assert!(log.contains("hook-output\n"));
}

#[test]
fn a_failing_alert_hook_is_noted_in_the_log_and_never_changes_the_exit_code() {
    let _turn = serial();
    let mut fx = Fx::new("hook-fails");
    fx.set("MAINTAINER_ALERT_CMD", "exit 3");
    fx.world.fix("gh api user", reply(0, "someone-else\n"));
    fx.world.fix("sh", reply(3, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    let log = std::fs::read_to_string(fx.logs().join(format!("{STAMP}-review.log"))).unwrap();
    assert!(
        log.contains("run.sh: MAINTAINER_ALERT_CMD failed; the marker and the log still stand\n")
    );
}

#[test]
fn a_transient_failure_does_not_call_the_alert_hook() {
    let _turn = serial();
    let mut fx = Fx::new("hook-transient");
    fx.set("MAINTAINER_ALERT_CMD", "echo hook");
    fx.world.fix("flock 9", reply(1, ""));
    assert_eq!(fx.run(&["fx", "review"]).rc, 75);
    assert!(fx.calls_of("sh").is_empty());
}

#[test]
fn a_helper_that_cannot_record_the_marker_writes_it_to_a_second_file_and_says_where() {
    let _turn = serial();
    let fx = Fx::new("marker");
    fx.world.fix("gh api user", reply(0, "someone-else\n"));
    fx.world.fix("maintainer failed", reply(1, "marker stdout\n"));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    // TMPDIR is the fixture's, and XDG_RUNTIME_DIR is not set.
    let second = fx.root.join("tmp/maintainer-failed.log");
    assert!(
        out.stderr.ends_with(&format!(
            "run.sh: could not even record the failure marker; wrote it to {} instead\n",
            second.display()
        )),
        "{}",
        out.stderr
    );
    assert!(!out.stderr.contains("marker stdout"));
    let text = std::fs::read_to_string(&second).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 1, "{text}");
    assert!(lines[0].starts_with(&format!("{ISO} fx/review ")), "{text}");
    assert!(lines[0].contains("someone-else"), "{text}");
}

#[test]
fn the_second_failure_file_is_under_the_runtime_directory_when_there_is_one() {
    let _turn = serial();
    let mut fx = Fx::new("marker-xdg");
    let runtime = fx.root.join("run-user");
    std::fs::create_dir_all(&runtime).unwrap();
    fx.set("XDG_RUNTIME_DIR", &runtime.to_string_lossy());
    fx.world.fix("gh api user", reply(0, "someone-else\n"));
    fx.world.fix("maintainer failed", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    let second = runtime.join("maintainer-failed.log");
    assert!(second.is_file(), "{}", out.stderr);
    assert!(out.stderr.contains(&format!("wrote it to {} instead\n", second.display())));
    assert!(!fx.root.join("tmp/maintainer-failed.log").exists());
}

#[test]
fn a_second_failure_file_that_cannot_be_written_is_named_in_the_last_line() {
    let _turn = serial();
    let mut fx = Fx::new("marker-both");
    // A directory where the file should be: the append fails and the marker has no home.
    let runtime = fx.root.join("run-user");
    std::fs::create_dir_all(runtime.join("maintainer-failed.log")).unwrap();
    fx.set("XDG_RUNTIME_DIR", &runtime.to_string_lossy());
    fx.world.fix("gh api user", reply(0, "someone-else\n"));
    fx.world.fix("maintainer failed", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    let second = runtime.join("maintainer-failed.log");
    // The shell names the file it could not open, with the reason, before `2>/dev/null` takes
    // effect; its own line follows.
    let tail = format!(
        "{}: line 298: {}: Is a directory\nrun.sh: could not even record the failure marker, and could not write it to {} either\n",
        fx.tree.join("lib/run.sh").display(),
        second.display(),
        second.display()
    );
    assert!(out.stderr.ends_with(&tail), "{}", out.stderr);
}

#[test]
fn a_marker_the_helper_records_leaves_no_second_file() {
    let _turn = serial();
    let fx = Fx::new("marker-ok");
    fx.world.fix("gh api user", reply(0, "someone-else\n"));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(!out.stderr.contains("could not even record"), "{}", out.stderr);
    assert!(!fx.root.join("tmp/maintainer-failed.log").exists());
}

#[test]
fn a_preview_refusal_records_no_marker_and_sends_no_toast() {
    let _turn = serial();
    let fx = Fx::new("preview-refusal");
    std::fs::remove_file(fx.tree.join("profiles/fx/prompts/review.md")).unwrap();
    let out = fx.run(&["--show-prompt", "fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.starts_with("required prompt input is missing or unreadable: "),
        "{}",
        out.stderr
    );
    assert_eq!(out.stdout, "");
    assert!(fx.helper_args("failed").is_empty());
    assert!(fx.calls_of("notify-send").is_empty());
}

// ----- the backend checks and the rehearsal --------------------------------------------------------------------------------------------

#[test]
fn a_backend_that_is_unusable_exits_1_with_its_message_and_the_install_fix_in_the_toast() {
    let _turn = serial();
    let mut fx = Fx::new("unusable");
    fx.backend.check = Err("claude not on PATH".to_string());
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert_eq!(out.stderr, format!("backend claude unusable: claude not on PATH\n"));
    let toast = fx.calls_of("notify-send").remove(0);
    assert!(toast.argv[6].starts_with("backend claude unusable: claude not on PATH\nfix  install it, then: maintainer-doctor\nlog  "), "{}", toast.argv[6]);
    assert!(!fx.state.join("run.lock").exists(), "the lock was taken before the backend check");
}

#[test]
fn post_off_on_a_backend_that_cannot_rehearse_exits_78() {
    let _turn = serial();
    let mut fx = Fx::new("no-rehearsal");
    fx.backend.rehearsal = false;
    fx.set("MAINTAINER_POST", "off");
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 78);
    assert_eq!(
        out.stderr,
        "backend 'claude' cannot enforce POST=off (no per-command deny list); use claude or opencode\n"
    );
}

#[test]
fn post_off_with_no_wall_rendered_exits_78_with_two_lines_and_no_marker() {
    let _turn = serial();
    let mut fx = Fx::new("no-wall");
    fx.set("MAINTAINER_POST", "off");
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 78);
    assert_eq!(
        out.stderr,
        "run.sh: POST=off but backend 'claude' has no rehearsal wall rendered for 'fx'\n        re-run ./install.sh, which renders it beside the live wall\n"
    );
    assert!(fx.helper_args("failed").is_empty());
    assert!(fx.calls_of("notify-send").is_empty());
    assert!(fx.logs().exists(), "the logs directory is made before the wall is checked");
}

#[test]
fn post_off_exports_the_wall_the_backend_names_and_the_prompt_says_rehearsal() {
    let _turn = serial();
    let mut fx = Fx::new("wall");
    fx.backend.wall = Some(Export {
        name: "MAINTAINER_SETTINGS".to_string(),
        value: "/the/wall.json".to_string(),
    });
    fx.set("MAINTAINER_POST", "off");
    let seen: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let sink = Arc::clone(&seen);
    fx.world.set_agent(Box::new(move |spec| {
        if let Source::File(path) = &spec.stages.first().stdin {
            *sink.lock().unwrap() = std::fs::read_to_string(path).unwrap();
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(0)] })
    }));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let agent = fx.calls_of("claude").remove(0);
    assert_eq!(agent.env.get("MAINTAINER_SETTINGS").map(String::as_str), Some("/the/wall.json"));
    assert_eq!(agent.env.get("MAINTAINER_POST").map(String::as_str), Some("off"));
    assert!(seen.lock().unwrap().contains("## This run is a REHEARSAL. Post nothing."));
    assert_eq!(fx.helper_args("start").len(), 1);
}

#[test]
fn a_preview_with_post_off_and_no_wall_says_so_and_goes_on() {
    let _turn = serial();
    let mut fx = Fx::new("preview-wall");
    fx.set("MAINTAINER_POST", "off");
    let out = fx.run(&["--show-prompt", "fx", "review"]);
    assert_eq!(out.rc, 0);
    assert_eq!(
        out.stderr,
        "run.sh: (preview) no rehearsal wall is rendered in this tree; a real\n        run would refuse here. ./install.sh renders it.\n"
    );
    assert!(out.stdout.contains("## This run is a REHEARSAL. Post nothing."));
}

#[test]
fn a_task_the_backend_may_not_run_exits_78() {
    let _turn = serial();
    let mut fx = Fx::new("allowed");
    fx.backend.allowed = Some(&["readonly-review"]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 78);
    assert_eq!(out.stderr, "backend 'claude' may only run: readonly-review (refused 'review')\n");
}

// Plan decision D18: a backend name with a slash or a dot-dot is refused.
#[test]
fn a_backend_name_with_a_slash_or_a_dot_dot_is_refused_plan_decision_d18() {
    let _turn = serial();
    for name in ["../backends/codex", "a/b", "..", "x..y"] {
        let mut fx = Fx::new("d18");
        fx.set("MAINTAINER_BACKEND", name);
        let out = fx.run(&["fx", "review"]);
        assert_eq!(out.rc, 64, "{name}");
        assert!(out.stderr.contains(&format!("no backend '{name}'")), "{name}: {}", out.stderr);
        assert!(!out.stderr.contains("No such file or directory"), "{name}: {}", out.stderr);
        assert!(fx.calls_of("claude").is_empty());
    }
}

#[test]
fn an_unknown_backend_name_exits_64_with_the_shells_source_error_and_the_alert() {
    let _turn = serial();
    let mut fx = Fx::new("nosuch");
    fx.set("MAINTAINER_BACKEND", "nosuch");
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 64);
    assert!(out.stderr.contains("nosuch.sh: No such file or directory"), "{}", out.stderr);
    assert!(out.stderr.contains("no backend 'nosuch'"), "{}", out.stderr);
    assert_eq!(fx.helper_args("failed").len(), 1);
}

#[test]
fn a_preview_of_an_unknown_backend_records_nothing() {
    let _turn = serial();
    let mut fx = Fx::new("nosuch-preview");
    fx.set("MAINTAINER_BACKEND", "nosuch");
    let out = fx.run(&["--show-prompt", "fx", "review"]);
    assert_eq!(out.rc, 64);
    assert!(fx.helper_args("failed").is_empty());
    assert!(fx.calls_of("notify-send").is_empty());
}

// ----- the arguments, the nested-run guard, the prompt inputs ----------------------------------------------------------------------------

#[test]
fn a_missing_argument_is_the_shells_usage_message_and_exit_1() {
    let _turn = serial();
    let fx = Fx::new("usage");
    let script = fx.tree.join("lib/run.sh").display().to_string();
    let out = fx.run(&[]);
    assert_eq!(out.rc, 1);
    assert_eq!(
        out.stderr,
        format!("{script}: line 58: 1: usage: run.sh [--show-prompt] <profile> <task>\n")
    );
    let out = fx.run(&["fx"]);
    assert_eq!(out.rc, 1);
    assert_eq!(
        out.stderr,
        format!("{script}: line 59: 2: usage: run.sh [--show-prompt] <profile> <task>\n")
    );
    let out = fx.run(&["--show-prompt"]);
    assert_eq!(out.rc, 1);
    assert!(out.stderr.contains("line 58: 1: usage"), "{}", out.stderr);
    let out = fx.run(&["", "review"]);
    assert_eq!(out.rc, 1);
    assert!(fx.keys().is_empty(), "{:?}", fx.keys());
}

#[test]
fn show_prompt_after_the_profile_is_read_as_the_task_name() {
    let _turn = serial();
    let fx = Fx::new("show-late");
    let out = fx.run(&["fx", "--show-prompt"]);
    assert_eq!(out.rc, 64);
    assert_eq!(out.stderr, "run.sh: unknown task '--show-prompt'\n");
}

#[test]
fn an_unknown_profile_and_an_unknown_task_exit_64_and_touch_nothing() {
    let _turn = serial();
    let fx = Fx::new("unknown");
    let out = fx.run(&["nope", "review"]);
    assert_eq!((out.rc, out.stderr.as_str()), (64, "run.sh: no profile 'nope'\n"));
    let out = fx.run(&["fx", "bogus"]);
    assert_eq!((out.rc, out.stderr.as_str()), (64, "run.sh: unknown task 'bogus'\n"));
    let out = fx.run(&["fx", "rev"]);
    assert_eq!(out.rc, 64);
    assert!(fx.keys().is_empty());
    assert!(!fx.logs().exists());
}

#[test]
fn starting_a_run_inside_a_run_exits_78_and_a_preview_inside_a_run_is_allowed() {
    let _turn = serial();
    let mut fx = Fx::new("nested");
    fx.set("MAINTAINER_IN_RUN", "other/task");
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 78);
    assert_eq!(
        out.stderr,
        "run.sh: already inside the run 'other/task'; refusing to start 'fx/review' from within it\n"
    );
    assert!(fx.keys().is_empty());
    let out = fx.run(&["nope", "review"]);
    assert_eq!(out.rc, 78, "the refusal comes before the profile check");
    assert_eq!(fx.run(&["--show-prompt", "fx", "review"]).rc, 0);
    fx.set("MAINTAINER_IN_RUN", "");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0, "an empty marker is not a marker");
}

#[test]
fn a_missing_task_file_exits_1_before_any_prompt_is_printed_and_a_missing_doctrine_after_start() {
    let _turn = serial();
    let fx = Fx::new("missing");
    std::fs::remove_file(fx.tree.join("lib/preamble-core.md")).unwrap();
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert_eq!(out.stderr, "preamble-core.md is missing; refusing to run without the doctrine\n");
    assert_eq!(fx.helper_args("start").len(), 1, "the doctrine is checked after start");
    assert!(fx.calls_of("claude").is_empty());
    assert!(fx.helper_args("finish").is_empty());
}

#[test]
fn the_maintainer_name_reaches_the_doctrine_literally_including_ampersand_and_pipe() {
    let _turn = serial();
    for name in ["A&B", "A|B", "A\\B"] {
        let fx = Fx::new("name");
        fx.profile_add(&format!("MAINTAINER_NAME='{name}'"));
        let out = fx.run(&["--show-prompt", "fx", "review"]);
        assert_eq!(out.rc, 0, "{name}: {}", out.stderr);
        assert!(
            out.stdout
                .contains(&format!("CORE doctrine for {name} working on fx/repo (again {name})")),
            "{name}: {}",
            out.stdout
        );
    }
}

// Plan decision D16 is preserved: the slug is not escaped, so `&` in it means the match.
#[test]
fn an_ampersand_in_the_slug_corrupts_the_doctrine_as_it_does_in_the_bash_plan_decision_d16() {
    let _turn = serial();
    let fx = Fx::new("d16");
    fx.profile_add("REPO_SLUG='fx/a&b'");
    let out = fx.run(&["--show-prompt", "fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert!(out.stdout.contains("working on fx/a__SLUG__b (again"), "{}", out.stdout);
}

#[test]
fn prose_style_raw_leaves_the_prose_out_and_any_other_value_keeps_it() {
    let _turn = serial();
    let fx = Fx::new("prose");
    fx.profile_add("PROSE_STYLE=raw");
    assert!(!fx.run(&["--show-prompt", "fx", "review"]).stdout.contains("PROSE-STYLE"));
    let fx = Fx::new("prose2");
    fx.profile_add("PROSE_STYLE=other");
    assert!(fx.run(&["--show-prompt", "fx", "review"]).stdout.contains("PROSE-STYLE rules"));
    // Only the exact word raw switches the prose off.
    let fx = Fx::new("prose-upper");
    fx.profile_add("PROSE_STYLE=RAW");
    assert!(fx.run(&["--show-prompt", "fx", "review"]).stdout.contains("PROSE-STYLE rules"));
    let fx = Fx::new("prose3");
    std::fs::remove_file(fx.tree.join("lib/prose-style.md")).unwrap();
    let out = fx.run(&["--show-prompt", "fx", "review"]);
    assert_eq!(out.rc, 0);
    assert!(!out.stdout.contains("PROSE-STYLE"));
}

#[test]
fn the_land_task_hands_the_process_to_the_helper_and_ends_with_its_status() {
    let _turn = serial();
    let fx = Fx::new("land");
    fx.profile_add("TASKS=\"review land\"");
    // No model is configured for it, and none is needed.
    fx.world.fix(
        "maintainer land",
        Reply { rc: 75, out: "#5: held\n".to_string(), err: "could not list\n".to_string() },
    );
    let out = fx.run(&["fx", "land"]);
    assert_eq!(
        (out.rc, out.stdout.as_str(), out.stderr.as_str()),
        (75, "#5: held\n", "could not list\n")
    );
    assert_eq!(fx.helper_args("land"), vec![vec!["land".to_string()]]);
    assert_eq!(
        fx.keys(),
        vec!["maintainer land".to_string()],
        "nothing else ran: no lock, no start, no agent"
    );
}

#[test]
fn a_preview_of_the_land_task_does_not_run_it_and_has_no_model_to_find() {
    let _turn = serial();
    let fx = Fx::new("land-preview");
    fx.profile_add("TASKS=\"review land\"");
    let out = fx.run(&["--show-prompt", "fx", "land"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.ends_with(": line 106: !model_var: no model configured for land\n"),
        "{}",
        out.stderr
    );
    assert!(fx.helper_args("land").is_empty());
}

#[test]
fn a_profile_without_a_helper_ends_the_land_task_on_the_unbound_name() {
    let _turn = serial();
    let fx = Fx::new("land-unbound");
    fx.profile_add("TASKS=\"review land\"");
    fx.profile_add("unset HELPER");
    let script = fx.tree.join("lib/run.sh").display().to_string();
    let out = fx.run(&["fx", "land"]);
    assert_eq!(out.rc, 1);
    assert_eq!(out.stderr, format!("{script}: line 105: HELPER: unbound variable\n"));
}

#[test]
fn a_task_name_that_is_not_a_shell_variable_name_dies_on_the_model_lookup_decision_f7() {
    let _turn = serial();
    let fx = Fx::new("hyphen");
    fx.profile_add("TASKS=\"review readonly-review\"");
    let script = fx.tree.join("lib/run.sh").display().to_string();
    let out = fx.run(&["fx", "readonly-review"]);
    assert_eq!(out.rc, 1);
    assert_eq!(
        out.stderr,
        format!("{script}: line 106: MODEL_readonly-review: invalid variable name\n")
    );
    let fx = Fx::new("nomodel");
    fx.profile_add("unset MODEL_review");
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.ends_with(": line 106: !model_var: no model configured for review\n"),
        "{}",
        out.stderr
    );
}

#[test]
fn the_helper_sees_the_exports_of_the_bash() {
    let _turn = serial();
    let mut fx = Fx::new("exports");
    fx.profile_add("SKILL_review=\"my-skill\"");
    fx.set("MAINTAINER_FORCE", "1");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let start = fx.calls_of("maintainer start").remove(0);
    let want = [
        ("MAINTAINER_PROFILE", "fx"),
        ("MAINTAINER_TASK", "review"),
        ("MAINTAINER_TASKS", "review issues"),
        ("MAINTAINER_SLUG", "fx/repo"),
        ("MAINTAINER_ACCOUNT", "fxacct"),
        ("MAINTAINER_POST", "on"),
        ("MAINTAINER_IN_RUN", "fx/review"),
        ("MAINTAINER_VERSION", "9.9.9"),
        ("MAINTAINER_COMMIT", "abc1234"),
        ("MAINTAINER_SKILL", "my-skill"),
        ("PROD_GLOBS", "bin/* lib/*"),
        ("CLAIM_LABEL", ""),
    ];
    for (name, value) in want {
        assert_eq!(start.env.get(name).map(String::as_str), Some(value), "{name}");
    }
    assert_eq!(start.env.get("MAINTAINER_STATE"), Some(&fx.state.to_string_lossy().into_owned()));
    assert_eq!(
        start.env.get("MAINTAINER_REPO"),
        Some(&fx.state.join("checkout").to_string_lossy().into_owned())
    );
    assert_eq!(
        start.env.get("MAINTAINER_SCRIPTS"),
        Some(&fx.tree.join("scripts").to_string_lossy().into_owned())
    );
    assert_eq!(
        start.env.get("PROFILE_DIR"),
        Some(&fx.tree.join("profiles/fx").to_string_lossy().into_owned())
    );
    assert_eq!(
        start.env.get("REPO_PATH"),
        Some(&fx.state.join("checkout").to_string_lossy().into_owned())
    );
}

#[test]
fn a_missing_checkout_is_cloned_from_the_origin_and_a_failing_clone_exits_1() {
    let _turn = serial();
    let mut fx = Fx::new("clone");
    std::fs::remove_dir_all(fx.state.join("checkout")).unwrap();
    fx.set("MAINTAINER_REPO_ORIGIN", "https://example.invalid/fx.git");
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1, "{}", out.stderr);
    let clone = fx.calls_of("git").remove(0);
    assert_eq!(
        clone.argv,
        vec![
            "git".to_string(),
            "clone".to_string(),
            "--quiet".to_string(),
            "https://example.invalid/fx.git".to_string(),
            fx.state.join("checkout").to_string_lossy().into_owned(),
        ]
    );
    let fx = Fx::new("clone-fails");
    std::fs::remove_dir_all(fx.state.join("checkout")).unwrap();
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr
            .contains("is not a git checkout and the profile sets no REPO_ORIGIN to clone from"),
        "{}",
        out.stderr
    );
    assert!(fx.calls_of("git").is_empty());
}

#[test]
fn the_exit_trap_runs_in_the_checkout_with_what_the_backend_exported_after_the_trap_was_set() {
    let _turn = serial();
    let fx = Fx::new("trap-env");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let leases = fx.calls_of("maintainer run-lease");
    let clear = leases.last().unwrap();
    assert_eq!(clear.argv[1..], strings(&["run-lease", "--clear"])[..]);
    assert_eq!(clear.cwd, Some(fx.state.join("checkout")));
    assert_eq!(clear.env.get("BACKEND_EXPORT").map(String::as_str), Some("1"));
    assert_eq!(clear.env.get("GH_TOKEN").map(String::as_str), Some(TOKEN));
    assert!(!clear.env.contains_key("MAINTAINER_FORCE"));
}

#[test]
fn a_preview_with_post_off_on_a_backend_that_cannot_rehearse_is_not_refused() {
    let _turn = serial();
    let mut fx = Fx::new("preview-no-rehearsal");
    fx.backend.rehearsal = false;
    fx.set("MAINTAINER_POST", "off");
    let out = fx.run(&["--show-prompt", "fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert!(
        out.stderr.starts_with("run.sh: (preview) no rehearsal wall is rendered in this tree"),
        "{}",
        out.stderr
    );
    assert!(out.stdout.contains("## This run is a REHEARSAL. Post nothing."));
}

#[test]
fn a_minimum_with_a_trailing_blank_makes_printf_complain_as_it_does_in_the_bash() {
    let _turn = serial();
    let fx = Fx::new("printf");
    fx.profile_add("MIN_HOURS_review=\" 6 \"");
    fx.last_ran("review", 3600);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0);
    assert_eq!(
        out.stdout,
        "skipped: review last ran 1h ago, minimum is 6h (MAINTAINER_FORCE=1 overrides)\n"
    );
    assert_eq!(
        out.stderr,
        format!(
            "{}: line 155: printf:  6 : invalid number\n",
            fx.tree.join("lib/run.sh").display()
        )
    );
}

// ----- what the review of the backends asked of the executor -------------------------------------------

#[test]
fn the_agent_inherits_the_whole_run_environment_name_by_name() {
    let _turn = serial();
    let mut fx = Fx::new("agent-inherits");
    let inherited = [
        ("XDG_DATA_HOME", "/xdg/data"),
        ("XDG_CONFIG_HOME", "/xdg/config"),
        ("HTTPS_PROXY", "http://proxy.invalid:3128"),
        ("NO_PROXY", "localhost"),
        ("ANTHROPIC_API_KEY", "sk-ant-fixture"),
        ("CODEX_HOME", "/codex"),
        ("CURSOR_API_KEY", "cursor-fixture"),
        ("SSH_AUTH_SOCK", "/run/user/1000/agent"),
        ("LANG", "en_US.UTF-8"),
        ("DISPLAY", ":3"),
    ];
    for (name, value) in inherited {
        fx.set(name, value);
    }
    fx.set("GH_TOKEN", "caller-token-value");
    fx.set("GITHUB_TOKEN", "caller-github-token");
    fx.set("MAINTAINER_FORCE", "1");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let agent = fx.calls_of("claude").remove(0);
    for (name, value) in inherited {
        assert_eq!(
            agent.env.get(name).map(String::as_str),
            Some(value),
            "{name} did not reach the agent"
        );
    }
    for name in ["HOME", "USER", "TZ", "TMPDIR", "MAINTAINER_GH_BACKOFF"] {
        assert_eq!(agent.env.get(name), fx.env.get(name), "{name}");
    }
    assert_eq!(
        agent.env.get("GH_TOKEN").map(String::as_str),
        Some(TOKEN),
        "GH_TOKEN is the pinned token"
    );
    assert!(!agent.env.contains_key("GITHUB_TOKEN"), "GITHUB_TOKEN is unset after the pin");
    assert!(!agent.env.contains_key("MAINTAINER_FORCE"), "the override is consumed");
    for name in [
        "PROFILE_DIR",
        "REPO_PATH",
        "MAINTAINER_REPO",
        "MAINTAINER_SLUG",
        "MAINTAINER_STATE",
        "MAINTAINER_ACCOUNT",
        "PROD_GLOBS",
        "CLAIM_LABEL",
        "MAINTAINER_PROFILE",
        "MAINTAINER_TASK",
        "MAINTAINER_TASKS",
        "MAINTAINER_SKILL",
        "MAINTAINER_IN_RUN",
        "MAINTAINER_POST",
        "MAINTAINER_VERSION",
        "MAINTAINER_COMMIT",
        "MAINTAINER_SCRIPTS",
    ] {
        assert!(agent.env.contains_key(name), "{name} did not reach the agent");
    }
    // PATH and LC_ALL belong to the process adapter, which gives the child the search path and the locale.
    assert!(!agent.env.contains_key("PATH") && !agent.env.contains_key("LC_ALL"));
}

#[test]
fn the_wall_a_backend_returns_is_in_the_variable_set_before_check_and_plan_and_reaches_every_stage()
{
    let _turn = serial();
    for name in ["MAINTAINER_SETTINGS", "MAINTAINER_CURSOR_DIR"] {
        let mut fx = Fx::new("wall-before-check");
        fx.backend.wall = Some(Export { name: name.to_string(), value: "/the/wall".to_string() });
        fx.set("MAINTAINER_POST", "off");
        assert_eq!(fx.run(&["fx", "review"]).rc, 0);
        let seen = fx.backend.seen.lock().unwrap().clone();
        let check_at = seen.iter().position(|line| *line == format!("check: {name}=/the/wall"));
        let plan_at = seen.iter().position(|line| *line == format!("plan: {name}=/the/wall"));
        assert!(check_at.is_some() && check_at < plan_at, "{seen:?}");
        assert!(seen.contains(&format!("plan: {name}=/the/wall")), "{seen:?}");
        assert_eq!(
            fx.calls_of("claude").remove(0).env.get(name).map(String::as_str),
            Some("/the/wall")
        );
        assert_eq!(
            fx.calls_of("maintainer finish").remove(0).env.get(name).map(String::as_str),
            Some("/the/wall")
        );
    }
}

#[test]
fn a_real_run_with_posting_on_exports_no_wall_variable() {
    let _turn = serial();
    let mut fx = Fx::new("no-wall-on");
    fx.backend.wall =
        Some(Export { name: "MAINTAINER_SETTINGS".to_string(), value: "/the/wall".to_string() });
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.backend.seen.lock().unwrap()[0], "check: MAINTAINER_SETTINGS=<unset>");
    assert!(!fx.calls_of("claude").remove(0).env.contains_key("MAINTAINER_SETTINGS"));
}

#[test]
fn the_log_notes_of_a_plan_are_appended_one_per_line_before_the_pipeline_starts() {
    let _turn = serial();
    let mut fx = Fx::new("log-notes");
    fx.backend.notes = vec!["first note".to_string(), "second note".to_string()];
    let before = Arc::new(Mutex::new(String::new()));
    let sink = Arc::clone(&before);
    fx.world.set_agent(Box::new(move |spec| {
        if let Sink::AppendFile(log) = &spec.stages.first().stdout {
            *sink.lock().unwrap() = std::fs::read_to_string(log).unwrap();
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(0)] })
    }));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(
        before.lock().unwrap().ends_with("first note\nsecond note\n"),
        "{}",
        before.lock().unwrap()
    );
}

#[test]
fn a_stage_starts_in_the_working_directory_the_plan_names() {
    let _turn = serial();
    let mut fx = Fx::new("stage-cwd");
    fx.backend.stage_cwd = Some(fx.root.join("tmp"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.calls_of("claude").remove(0).cwd, Some(fx.root.join("tmp")));
}

#[test]
fn a_key_a_plan_puts_in_its_stage_environment_does_not_reach_finish_the_digest_or_the_lease() {
    let _turn = serial();
    let mut fx = Fx::new("stage-key");
    fx.backend.stage_env = vec![("GROQ_API_KEY".to_string(), "gsk_stage_only_secret".to_string())];
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0);
    assert_eq!(
        fx.calls_of("claude").remove(0).env.get("GROQ_API_KEY").map(String::as_str),
        Some("gsk_stage_only_secret")
    );
    for call in fx.world.calls() {
        if call.key != "claude" {
            assert!(!call.env.contains_key("GROQ_API_KEY"), "{} saw the key", call.key);
        }
    }
    assert!(
        !out.stderr.contains("gsk_stage_only_secret")
            && !fx.read_log().contains("gsk_stage_only_secret")
    );
}

#[test]
fn the_search_path_gets_the_local_bin_then_the_cargo_bin_then_the_callers_path() {
    let _turn = serial();
    let fx = Fx::new("path-prefix");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let home = fx.home.display();
    let paths = fx.paths.lock().unwrap().clone();
    assert_eq!(paths.first().map(String::as_str), Some("/usr/bin:/bin"), "{paths:?}");
    assert_eq!(
        paths.last().map(String::as_str),
        Some(format!("{home}/.local/bin:{home}/.cargo/bin:/usr/bin:/bin").as_str()),
        "{paths:?}"
    );
}

#[test]
fn a_stamp_that_is_a_directory_is_not_a_stamp_and_the_run_goes_ahead() {
    let _turn = serial();
    let fx = Fx::new("stamp-dir");
    let stamp = fx.state.join("state/last-review.json");
    std::fs::create_dir_all(&stamp).unwrap();
    // Dated an hour before the fixture clock, so that a directory read as a stamp would skip.
    let touch = ProcSpec::command(
        "touch",
        ["-d", &format!("@{}", EPOCH - 3600), stamp.to_str().unwrap()],
        Duration::from_secs(10),
    );
    assert_eq!(
        RealProc::new("/usr/bin:/bin", Vec::new()).run(&touch).unwrap().exit,
        ProcExit::Code(0)
    );
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(out.stdout, "");
    assert_eq!(fx.helper_args("start").len(), 1);
}

/// Records, at every call of the helper's `run-lease`, whether descriptor `fd` still
/// names the lock file. The last call is the one that clears the lease.
fn watch_the_lock(fx: &Fx) -> Arc<Mutex<Vec<bool>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (record, lock) = (Arc::clone(&seen), Arc::clone(&fx.lock_fd));
    fx.world.on_call(
        "maintainer run-lease",
        Box::new(move || {
            if let Some((fd, path)) = lock.lock().unwrap().clone() {
                let open = std::fs::read_link(format!("/proc/self/fd/{fd}")).ok() == Some(path);
                record.lock().unwrap().push(open);
            }
        }),
    );
    seen
}

#[test]
fn the_run_lock_is_held_until_the_lease_is_cleared_on_a_normal_return() {
    let _turn = serial();
    let fx = Fx::new("lock-held-normal");
    let seen = watch_the_lock(&fx);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert!(seen.iter().all(|open| *open), "the lock was closed before a lease call: {seen:?}");
}

#[test]
fn the_run_lock_is_held_until_the_scrub_has_finished_when_the_pass_panics() {
    let _turn = serial();
    let fx = Fx::new("lock-held-panic");
    let seen = watch_the_lock(&fx);
    fx.world.set_agent(Box::new(|_| panic!("the agent blew up")));
    let outcome =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fx.run(&["fx", "review"])));
    assert!(outcome.is_err());
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert!(
        seen.iter().all(|open| *open),
        "the lock was released before the lease was cleared: {seen:?}"
    );
}

#[test]
fn the_exit_trap_still_clears_the_lease_after_the_pipe_port_has_closed_to_new_stages() {
    let _turn = serial();
    let fx = Fx::new("trap-after-stop");
    let world = Arc::clone(&fx.world);
    fx.world.set_agent(Box::new(move |_| {
        // What the signal thread does first: no stage starts from here on. Then the pass dies.
        world.pipe_closed.store(true, std::sync::atomic::Ordering::SeqCst);
        panic!("the pass ends here");
    }));
    let outcome =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fx.run(&["fx", "review"])));
    assert!(outcome.is_err());
    let leases = fx.calls_of("maintainer run-lease");
    let clear = leases.last().unwrap();
    assert_eq!(
        clear.argv[1..],
        strings(&["run-lease", "--clear"])[..],
        "the lease was not cleared"
    );
    assert_eq!(clear.via, "proc", "the exit trap called the helper through the pipe port");
}

/// The read half of the guard: a pre-lock log that cannot be read is not folded, so it must not be
/// deleted either. A dangling link stands in for a file that fails to read, and unlike a mode of
/// 000 it fails for root too.
#[test]
fn an_unreadable_pre_lock_log_is_kept_because_nothing_was_appended_from_it() {
    let _turn = serial();
    let fx = Fx::new("fold-unreadable");
    std::fs::create_dir_all(fx.logs()).unwrap();
    let by_id = fx.logs().join("2026-02-02T02-02-review.log");
    std::fs::write(&by_id, "an earlier run wrote this\n").unwrap();
    let pre_lock = fx.logs().join(format!("{STAMP}-review.log"));
    let replaced = pre_lock.clone();
    fx.world.on_call(
        "maintainer start",
        Box::new(move || {
            std::fs::remove_file(&replaced).unwrap();
            std::os::unix::fs::symlink("/nonexistent/pre-lock-log", &replaced).unwrap();
        }),
    );
    fx.world.fix("maintainer start", reply(0, "=== maintainer 2026-02-02T02-02-review ===\n"));
    drop(fx.run(&["fx", "review"]));
    assert!(
        std::fs::symlink_metadata(&pre_lock).is_ok(),
        "pre-lock log was deleted after its read failed"
    );
}

// ----- tasks that have stopped (magent#335) ----------------------------------------------------
//
// Every run judges the OTHER tasks of its profile against what their own timers allow: two
// firings of the schedule the cadence gate lets through, plus `TimeoutStartSec` and
// `RandomizedDelaySec`. A missing last-<task>.json is judged by the timer stamp, then by the
// state directory. The fixture timers (all fire from EPOCH + 1 h):
//
//   review  every 6 h,  MIN_HOURS 6,  delay 5 min,  timeout 2 h  ->  12 h + 2 h + 5 min = 14h05m
//   issues  every 12 h, MIN_HOURS 36, delay 10 min, timeout 1 h  ->  48 h + 1 h + 10 min = 49h10m
//   ci      every 24 h, MIN_HOURS 6,  delay 5 min,  timeout 3 h  ->  48 h + 3 h + 5 min = 51h05m
//
// `fx review` judges issues, so a run of review never judges review. The decision itself is held
// to tests/fixtures/overdue.tsv by the mx-profile tests.

const ISSUES_LATE: &str = "issues is overdue: last success 75h36m ago, limit 49h10m (48h00m for 2 firings of maintainer@fx-issues.timer, 1h00m TimeoutStartSec, 0h10m RandomizedDelaySec)";
const ISSUES_LIMIT_SECS: i64 = 49 * 3600 + 10 * 60;
const REVIEW_LIMIT_SECS: i64 = 14 * 3600 + 5 * 60;

fn set_mtime(path: &Path, seconds_ago: i64) {
    let when =
        std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(EPOCH - seconds_ago).unwrap());
    std::fs::File::open(path).unwrap().set_modified(when).unwrap();
}

fn mtime_of(path: &Path) -> i64 {
    let since = std::fs::metadata(path).unwrap().modified().unwrap();
    i64::try_from(since.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()).unwrap()
}

/// `systemd-analyze calendar` prints a firing as `Mon 2026-01-05 12:00:00 UTC`.
fn utc_line(epoch: i64) -> String {
    let days = epoch.div_euclid(86_400);
    let secs = epoch.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"]
        [usize::try_from(days.rem_euclid(7)).unwrap()];
    format!(
        "{weekday} {year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// What `systemctl --user show` says about the timer of a task, and what a test changes in it.
struct Show {
    load: &'static str,
    active: &'static str,
    file: &'static str,
    last_trigger: Option<i64>,
    next: &'static str,
    delay: &'static str,
    calendar: bool,
}

impl Show {
    fn healthy(delay: &'static str) -> Self {
        Self {
            load: "loaded",
            active: "active",
            file: "enabled",
            last_trigger: None,
            next: "@1767229200",
            delay,
            calendar: true,
        }
    }

    fn text(&self, task: &str, spec: &str) -> String {
        use std::fmt::Write as _;
        let mut text = format!(
            "LoadState={}\nActiveState={}\nUnitFileState={}\nLastTriggerUSec={}\nNextElapseUSecRealtime={}\nRandomizedDelayUSec={}\nUnit=maintainer@fx-{task}.service\n",
            self.load,
            self.active,
            self.file,
            self.last_trigger.map(|at| format!("@{at}")).unwrap_or_default(),
            self.next,
            self.delay,
        );
        if self.calendar {
            writeln!(
                text,
                "TimersCalendar={{ OnCalendar={spec} ; next_elapse={} }}",
                utc_line(EPOCH + 3600)
            )
            .unwrap();
        }
        text
    }
}

fn calendar_output(spec: &str, gap: i64) -> String {
    use std::fmt::Write as _;
    let mut text = format!("  Original form: {spec}\nNormalized form: {spec}\n");
    for n in 0..16 {
        let at = EPOCH + 3600 + gap * n;
        let label =
            if n == 0 { "    Next elapse".to_string() } else { format!("       Iter. #{}", n + 1) };
        writeln!(text, "{label}: {}", utc_line(at)).unwrap();
    }
    text
}

impl Fx {
    /// The state directory of an established profile: logs/ and runs/ exist, so the run does not
    /// create them, and the directory keeps the mtime the test gives it.
    fn established(&self) {
        for dir in ["logs", "runs", "state"] {
            std::fs::create_dir_all(self.state.join(dir)).unwrap();
        }
    }

    fn report(&self) -> PathBuf {
        self.state.join("runs").join(format!("{RUN_ID}.md"))
    }

    /// What the agent leaves behind for `finish` to accept.
    fn write_report(&self) {
        std::fs::write(self.report(), "# report\nline one\nline two\nline three\n").unwrap();
    }

    fn mark(&self, task: &str) -> PathBuf {
        self.state.join("state").join(format!("overdue-{task}.notified"))
    }

    fn timer_stamp(&self, task: &str, seconds_ago: i64) {
        let dir = self.home.join(".local/share/systemd/timers");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("stamp-maintainer@fx-{task}.timer"));
        std::fs::write(&file, "").unwrap();
        set_mtime(&file, seconds_ago);
    }

    /// Scripts the timer, the service and the schedule of `task`.
    fn timer_with(&self, task: &str, spec: &str, gap: i64, timeout: &str, show: &Show) {
        self.world.fix(
            &format!("systemctl timer maintainer@fx-{task}.timer"),
            reply(0, &show.text(task, spec)),
        );
        self.world.fix(
            &format!("systemctl timeout maintainer@fx-{task}.service"),
            reply(0, &format!("TimeoutStartUSec={timeout}\n")),
        );
        self.world.fix(&format!("systemd-analyze {spec}"), reply(0, &calendar_output(spec, gap)));
    }

    fn timer(&self, task: &str) {
        let (spec, gap, delay, timeout) = match task {
            "review" => ("*-*-* 00/6:00:00", 6 * 3600, "5min", "2h"),
            "issues" => ("*-*-* 06,18:00:00", 12 * 3600, "10min", "1h"),
            _ => ("*-*-* 03:00:00", 24 * 3600, "5min", "3h"),
        };
        self.timer_with(task, spec, gap, timeout, &Show::healthy(delay));
    }

    /// A user session that answers, and the timers of the tasks the fixture profile has.
    fn session(&self) {
        self.world.fix("systemctl env", reply(0, "HOME=/home/fx\n"));
        for task in ["review", "issues", "ci"] {
            self.timer(task);
        }
    }

    fn overdue_popups(&self) -> Vec<Vec<String>> {
        self.calls_of("notify-send")
            .into_iter()
            .map(|call| call.argv)
            .filter(|argv| argv[5].ends_with("· OVERDUE"))
            .collect()
    }

    fn first_report_line(&self) -> String {
        std::fs::read_to_string(self.report())
            .unwrap()
            .lines()
            .next()
            .unwrap_or_default()
            .to_string()
    }

    /// A pass of `review` with a session, an established profile and a report to stamp.
    fn overdue_fx(tag: &str) -> Self {
        let fx = Self::new(tag);
        fx.session();
        fx.established();
        fx.write_report();
        fx
    }
}

#[test]
fn a_last_success_past_the_limit_raises_the_critical_popup_logs_it_and_heads_the_report() {
    let _turn = serial();
    let fx = Fx::overdue_fx("overdue-late");
    fx.last_ran("issues", 272_160);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let popups = fx.overdue_popups();
    assert_eq!(popups.len(), 1, "{popups:?}");
    assert_eq!(popups[0][1..5], strings(&["-u", "critical", "-a", "maintainer"])[..]);
    assert_eq!(popups[0][5], "maintainer · fx issues · OVERDUE");
    assert_eq!(
        popups[0][6],
        format!(
            "{ISSUES_LATE}\nfix  systemctl --user status maintainer@fx-issues.timer\nlog  {}",
            fx.log().display()
        )
    );
    assert!(fx.read_log().contains(&format!("overdue: {ISSUES_LATE}\n")));
    let report = std::fs::read_to_string(fx.report()).unwrap();
    assert_eq!(report, format!("> {ISSUES_LATE}\n\n# report\nline one\nline two\nline three\n"));
    assert!(fx.helper_args("failed").is_empty(), "an overdue task is not a failure");
    assert_eq!(mtime_of(&fx.mark("issues")), EPOCH, "the mark carries the clock the decision used");
}

#[test]
fn a_report_that_is_not_on_disk_is_not_stamped_and_the_log_says_nothing_about_it() {
    let _turn = serial();
    let fx = Fx::new("overdue-no-report");
    fx.session();
    fx.established();
    fx.last_ran("issues", 272_160);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(!fx.report().exists());
    let log = fx.read_log();
    assert!(!log.contains("could not write the overdue finding"), "{log}");
    assert!(!log.contains("the finding is on the first line"), "{log}");
}

#[test]
fn the_overdue_check_asks_the_session_then_the_clock_then_the_timer_its_service_and_its_schedule() {
    let _turn = serial();
    let fx = Fx::overdue_fx("overdue-calls");
    fx.last_ran("issues", 3600);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let keys = fx.keys();
    let at = keys.iter().position(|k| k == "systemctl env").expect("the session was asked");
    assert_eq!(
        keys[at - 1..at + 5],
        [
            "date -Is",
            "systemctl env",
            "date +%s",
            "systemctl timer maintainer@fx-issues.timer",
            "systemctl timeout maintainer@fx-issues.service",
            "systemd-analyze *-*-* 06,18:00:00",
        ]
    );
    let timer = &fx.calls_of("systemctl timer maintainer@fx-issues.timer")[0].argv;
    assert_eq!(
        timer[..5],
        strings(&["systemctl", "--user", "show", "--timestamp=unix", "maintainer@fx-issues.timer"])
            [..]
    );
    let calendar = &fx.calls_of("systemd-analyze *-*-* 06,18:00:00")[0].argv;
    assert_eq!(
        calendar[..],
        strings(&[
            "systemd-analyze",
            "calendar",
            "--iterations=400",
            &format!("--base-time=@{EPOCH}"),
            "*-*-* 06,18:00:00"
        ])[..]
    );
}

#[test]
fn a_last_success_at_the_limit_is_on_time_and_one_second_past_it_is_overdue() {
    let _turn = serial();
    for seconds in [170_000, ISSUES_LIMIT_SECS] {
        let fx = Fx::overdue_fx("overdue-on-time");
        fx.last_ran("issues", seconds);
        assert_eq!(fx.run(&["fx", "review"]).rc, 0);
        assert!(fx.overdue_popups().is_empty(), "{seconds}");
        assert!(!fx.read_log().contains("overdue:"), "{seconds}");
        assert_eq!(fx.first_report_line(), "# report", "{seconds}");
        assert!(!fx.mark("issues").exists(), "{seconds}");
    }
    let fx = Fx::overdue_fx("overdue-one-second");
    fx.last_ran("issues", ISSUES_LIMIT_SECS + 1);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.first_report_line().contains("last success 49h10m ago, limit 49h10m"));
}

#[test]
fn each_task_is_judged_by_its_own_timer_so_a_run_of_issues_judges_review_by_review() {
    let _turn = serial();
    let fx = Fx::overdue_fx("overdue-other-timer");
    fx.last_ran("review", REVIEW_LIMIT_SECS + 1);
    fx.last_ran("issues", 150_000);
    assert_eq!(fx.run(&["fx", "issues"]).rc, 0);
    assert_eq!(
        fx.first_report_line(),
        "> review is overdue: last success 14h05m ago, limit 14h05m (12h00m for 2 firings of maintainer@fx-review.timer, 2h00m TimeoutStartSec, 0h05m RandomizedDelaySec)"
    );
    // The same age for issues is on time: its own timer allows 49h10m.
    assert!(fx.calls_of("systemctl timer maintainer@fx-issues.timer").is_empty());
    assert_eq!(fx.calls_of("systemctl timer maintainer@fx-review.timer").len(), 1);
}

#[test]
fn the_task_a_run_is_running_is_not_judged_by_that_run() {
    let _turn = serial();
    let mut fx = Fx::overdue_fx("overdue-own-task");
    fx.set("MAINTAINER_FORCE", "1");
    fx.last_ran("review", 2_000_000);
    fx.last_ran("issues", 3600);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.overdue_popups().is_empty());
    assert_eq!(fx.first_report_line(), "# report");
    assert!(fx.calls_of("systemctl timer maintainer@fx-review.timer").is_empty());
}

#[test]
fn a_missing_file_is_judged_by_the_timer_stamp_and_then_by_the_state_directory_and_the_finding_says_which()
 {
    let _turn = serial();
    // An old state directory.
    let fx = Fx::overdue_fx("overdue-state-dir");
    set_mtime(&fx.state, 272_160);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(
        fx.first_report_line(),
        "> issues is overdue: no completion on record and the state directory is 75h36m old, limit 49h10m (48h00m for 2 firings of maintainer@fx-issues.timer, 1h00m TimeoutStartSec, 0h10m RandomizedDelaySec)"
    );
    // An old stamp in a young directory.
    let fx = Fx::overdue_fx("overdue-stamp");
    fx.timer_stamp("issues", 272_160);
    set_mtime(&fx.state, 300);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(
        fx.first_report_line()
            .contains("no completion on record and the timer stamp is 75h36m old")
    );
    // A young stamp outranks an old directory.
    let fx = Fx::overdue_fx("overdue-stamp-young");
    fx.timer_stamp("issues", 3600);
    set_mtime(&fx.state, 272_160);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.overdue_popups().is_empty());
    // A file that exists outranks both.
    let fx = Fx::overdue_fx("overdue-file-wins");
    fx.last_ran("issues", 3600);
    fx.timer_stamp("issues", 999_999);
    set_mtime(&fx.state, 999_999);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.overdue_popups().is_empty());
}

#[test]
fn a_missing_file_in_a_profile_five_minutes_old_is_not_overdue() {
    let _turn = serial();
    let fx = Fx::overdue_fx("overdue-new-profile");
    set_mtime(&fx.state, 300);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.overdue_popups().is_empty());
    assert_eq!(fx.first_report_line(), "# report");
    assert!(!fx.mark("issues").exists());
}

#[test]
fn min_hours_zero_or_empty_judges_by_the_raw_schedule_and_a_word_is_a_finding_that_asks_no_timer() {
    let _turn = serial();
    // No gate to model: 2 consecutive 12 h gaps, 24h + 1h + 10 min = 25h10m.
    for line in ["MIN_HOURS_issues=0", "MIN_HOURS_issues=\"\""] {
        let fx = Fx::new("overdue-ungated");
        fx.session();
        fx.profile_add(line);
        fx.established();
        fx.write_report();
        fx.last_ran("issues", 100_000);
        assert_eq!(fx.run(&["fx", "review"]).rc, 0);
        assert_eq!(
            fx.first_report_line(),
            "> issues is overdue: last success 27h46m ago, limit 25h10m (24h00m for 2 firings of maintainer@fx-issues.timer, 1h00m TimeoutStartSec, 0h10m RandomizedDelaySec)",
            "{line}"
        );
    }
    let fx = Fx::new("overdue-unreadable");
    fx.session();
    fx.profile_add("MIN_HOURS_issues=six");
    fx.established();
    fx.write_report();
    fx.last_ran("issues", 3600);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let finding = "issues: MIN_HOURS_issues='six' is not a whole number of hours, so its cadence gate cannot be modelled and the task was not judged";
    assert_eq!(fx.overdue_popups().len(), 1);
    assert!(fx.read_log().contains(&format!("overdue: {finding}\n")));
    assert_eq!(fx.first_report_line(), format!("> {finding}"));
    assert!(fx.calls_of("systemctl timer maintainer@fx-issues.timer").is_empty());
}

#[test]
fn a_leading_zero_in_min_hours_is_decimal() {
    let _turn = serial();
    let fx = Fx::new("overdue-leading-zero");
    fx.session();
    fx.profile_add("MIN_HOURS_issues=036");
    fx.established();
    fx.write_report();
    fx.last_ran("issues", 272_160);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.first_report_line(), format!("> {ISSUES_LATE}"));
}

#[test]
fn the_popup_goes_out_once_a_day_per_task_and_a_held_popup_leaves_the_mark_alone() {
    let _turn = serial();
    // An hour old: held, and the log says why. The finding is still in the report.
    let fx = Fx::overdue_fx("overdue-rate-hour");
    fx.last_ran("issues", 272_160);
    std::fs::write(fx.mark("issues"), "").unwrap();
    set_mtime(&fx.mark("issues"), 3600);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.overdue_popups().is_empty());
    assert!(
        fx.read_log().contains("overdue: issues was reported less than a day ago, so no popup\n")
    );
    assert_eq!(fx.first_report_line(), format!("> {ISSUES_LATE}"));
    // 23h59m59s old: held, and holding does not refresh the mark.
    let fx = Fx::overdue_fx("overdue-rate-23h59");
    fx.last_ran("issues", 272_160);
    std::fs::write(fx.mark("issues"), "").unwrap();
    set_mtime(&fx.mark("issues"), 86_399);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.overdue_popups().is_empty());
    assert_eq!(mtime_of(&fx.mark("issues")), EPOCH - 86_399);
    // Exactly a day old: out, and the mark moves to now.
    let fx = Fx::overdue_fx("overdue-rate-24h");
    fx.last_ran("issues", 272_160);
    std::fs::write(fx.mark("issues"), "").unwrap();
    set_mtime(&fx.mark("issues"), 86_400);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.overdue_popups().len(), 1);
    assert_eq!(mtime_of(&fx.mark("issues")), EPOCH);
    // A mark from a clock that ran ahead does not hold the popup.
    let fx = Fx::overdue_fx("overdue-rate-future");
    fx.last_ran("issues", 272_160);
    std::fs::write(fx.mark("issues"), "").unwrap();
    set_mtime(&fx.mark("issues"), -3600);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.overdue_popups().len(), 1);
}

#[test]
fn a_second_run_an_hour_later_puts_the_finding_in_its_report_and_raises_no_second_popup() {
    let _turn = serial();
    let fx = Fx::overdue_fx("overdue-second-run");
    fx.last_ran("issues", 272_160);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.overdue_popups().len(), 1);
    fx.write_report();
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.overdue_popups().len(), 1, "the second run raised a second popup");
    assert_eq!(fx.first_report_line(), format!("> {ISSUES_LATE}"));
}

#[test]
fn each_task_has_its_own_mark_and_the_report_names_every_overdue_task_in_task_order() {
    let _turn = serial();
    let fx = Fx::new("overdue-per-task");
    fx.session();
    fx.profile_add("TASKS=\"review issues ci\"");
    fx.profile_add("MIN_HOURS_ci=6");
    fx.established();
    fx.write_report();
    fx.last_ran("issues", 272_160);
    fx.last_ran("ci", 190_000);
    std::fs::write(fx.mark("issues"), "").unwrap();
    set_mtime(&fx.mark("issues"), 3600);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let popups = fx.overdue_popups();
    assert_eq!(popups.len(), 1);
    assert_eq!(popups[0][5], "maintainer · fx ci · OVERDUE");
    assert_eq!(mtime_of(&fx.mark("ci")), EPOCH);
    let report = std::fs::read_to_string(fx.report()).unwrap();
    let head: Vec<&str> = report.lines().take(3).collect();
    assert_eq!(
        head,
        [
            format!("> {ISSUES_LATE}").as_str(),
            "> ci is overdue: last success 52h46m ago, limit 51h05m (48h00m for 2 firings of maintainer@fx-ci.timer, 3h00m TimeoutStartSec, 0h05m RandomizedDelaySec)",
            ""
        ]
    );
}

#[test]
fn a_run_that_cannot_reach_github_still_raises_the_popup_before_it_exits_75() {
    let _turn = serial();
    let fx = Fx::new("overdue-before-network");
    fx.session();
    fx.established();
    fx.last_ran("issues", 272_160);
    fx.world.fix("gh api user", reply(1, ""));
    assert_eq!(fx.run(&["fx", "review"]).rc, 75);
    assert_eq!(fx.overdue_popups().len(), 1);
    let keys = fx.keys();
    let popup = keys.iter().position(|k| k == "notify-send").unwrap();
    let first_gh = keys.iter().position(|k| k == "gh api user").unwrap();
    assert!(popup < first_gh, "the popup came after the first call to GitHub: {keys:?}");
}

#[test]
fn a_preview_judges_nothing_asks_systemd_nothing_notifies_nobody_and_writes_no_mark() {
    let _turn = serial();
    let fx = Fx::new("overdue-preview");
    fx.session();
    fx.established();
    fx.last_ran("issues", 272_160);
    assert_eq!(fx.run(&["--show-prompt", "fx", "review"]).rc, 0);
    assert!(fx.calls_of("notify-send").is_empty());
    assert!(fx.calls_of("systemctl env").is_empty());
    assert!(!fx.mark("issues").exists());
}

#[test]
fn a_report_finish_refuses_and_a_report_that_is_not_on_disk_are_left_as_they_are() {
    let _turn = serial();
    let fx = Fx::overdue_fx("overdue-refused");
    fx.last_ran("issues", 272_160);
    fx.world.fix("maintainer finish", reply(1, "maintainer: fixture rather than a report\n"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 1);
    assert_eq!(fx.first_report_line(), "# report");
    let fx = Fx::new("overdue-no-report");
    fx.session();
    fx.established();
    fx.last_ran("issues", 272_160);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(!fx.report().exists(), "the stamp created a report nobody wrote");
}

#[test]
fn notification_off_silences_the_popup_and_leaves_the_log_line_and_the_report_line() {
    let _turn = serial();
    let mut fx = Fx::overdue_fx("overdue-notify-off");
    fx.set("MAINTAINER_NOTIFY", "off");
    fx.last_ran("issues", 272_160);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.calls_of("notify-send").is_empty());
    assert!(fx.read_log().contains(&format!("overdue: {ISSUES_LATE}\n")));
    assert_eq!(fx.first_report_line(), format!("> {ISSUES_LATE}"));
}

#[test]
fn the_alert_hook_hears_an_overdue_finding_for_the_overdue_task_and_not_a_held_one() {
    let _turn = serial();
    let mut fx = Fx::overdue_fx("overdue-hook");
    fx.set("MAINTAINER_ALERT_CMD", "echo hook");
    fx.last_ran("issues", 272_160);
    fx.world.fix("sh", reply(0, "hook-output\n"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let hook = fx.calls_of("sh").remove(0);
    assert_eq!(hook.argv[..3], strings(&["sh", "-c", "echo hook"])[..]);
    assert_eq!(hook.argv[3], fx.tree.join("lib/run.sh").to_string_lossy());
    assert_eq!(hook.argv[4], ISSUES_LATE);
    assert_eq!(hook.env.get("MAINTAINER_ALERT_TASK").map(String::as_str), Some("fx/issues"));
    assert!(fx.read_log().contains("hook-output\n"));
    // A failing hook is noted and never stops the run.
    let mut fx = Fx::overdue_fx("overdue-hook-fails");
    fx.set("MAINTAINER_ALERT_CMD", "exit 3");
    fx.last_ran("issues", 272_160);
    fx.world.fix("sh", reply(3, ""));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.read_log().contains(
        "run.sh: MAINTAINER_ALERT_CMD failed; the finding is in this log and in the report\n"
    ));
    // A held popup does not run the hook.
    let mut fx = Fx::overdue_fx("overdue-hook-held");
    fx.set("MAINTAINER_ALERT_CMD", "echo hook");
    fx.last_ran("issues", 272_160);
    std::fs::write(fx.mark("issues"), "").unwrap();
    set_mtime(&fx.mark("issues"), 3600);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.calls_of("sh").is_empty());
}

#[test]
fn a_timer_that_cannot_run_is_a_finding_with_a_popup_even_when_the_last_success_is_fresh() {
    let _turn = serial();
    let spec = "*-*-* 06,18:00:00";
    let cases: [(&str, Show, &str); 5] = [
        (
            "not installed",
            Show { load: "not-found", ..Show::healthy("10min") },
            "is not installed (LoadState=not-found)",
        ),
        (
            "inactive",
            Show { active: "inactive", ..Show::healthy("10min") },
            "is not active (ActiveState=inactive)",
        ),
        (
            "disabled",
            Show { file: "disabled", ..Show::healthy("10min") },
            "is disabled (UnitFileState=disabled)",
        ),
        (
            "no next elapse",
            Show { next: "@0", ..Show::healthy("10min") },
            "has no next elapse (NextElapseUSecRealtime=@0)",
        ),
        (
            "no schedule",
            Show { calendar: false, ..Show::healthy("10min") },
            "has no OnCalendar line, so it has no schedule to judge",
        ),
    ];
    for (name, show, reason) in cases {
        let fx = Fx::overdue_fx("overdue-timer-cannot-run");
        fx.timer_with("issues", spec, 12 * 3600, "1h", &show);
        fx.last_ran("issues", 100);
        assert_eq!(fx.run(&["fx", "review"]).rc, 0, "{name}");
        let finding = format!("issues: timer maintainer@fx-issues.timer {reason}");
        assert_eq!(fx.first_report_line(), format!("> {finding}"), "{name}");
        let popups = fx.overdue_popups();
        assert_eq!(popups.len(), 1, "{name}");
        assert_eq!(popups[0][5], "maintainer · fx issues · OVERDUE", "{name}");
        assert!(fx.read_log().contains(&format!("overdue: {finding}\n")), "{name}");
        assert!(fx.mark("issues").exists(), "{name}");
    }
}

#[test]
fn a_timer_systemd_cannot_read_and_a_schedule_systemd_cannot_expand_are_findings_naming_the_reason()
{
    let _turn = serial();
    let fx = Fx::overdue_fx("overdue-unreadable-timer");
    fx.world.fix(
        "systemctl timer maintainer@fx-issues.timer",
        Reply {
            rc: 1,
            out: String::new(),
            err: "Failed to connect to bus\nsecond line\n".to_string(),
        },
    );
    fx.last_ran("issues", 100);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(
        fx.first_report_line(),
        "> issues: timer maintainer@fx-issues.timer could not be read: systemctl exited 1: Failed to connect to bus"
    );
    let fx = Fx::overdue_fx("overdue-unreadable-calendar");
    fx.world.fix(
        "systemd-analyze *-*-* 06,18:00:00",
        Reply {
            rc: 1,
            out: String::new(),
            err: "Failed to parse calendar specification\n".to_string(),
        },
    );
    fx.last_ran("issues", 100);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(
        fx.first_report_line(),
        "> issues: timer maintainer@fx-issues.timer could not be read: OnCalendar=*-*-* 06,18:00:00: systemd-analyze exited 1: Failed to parse calendar specification"
    );
    let fx = Fx::overdue_fx("overdue-infinite-timeout");
    fx.world.fix(
        "systemctl timeout maintainer@fx-issues.service",
        reply(0, "TimeoutStartUSec=infinity\n"),
    );
    fx.last_ran("issues", 100);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(
        fx.first_report_line(),
        "> issues: timer maintainer@fx-issues.timer has a service with TimeoutStartSec=infinity, so a run has no time bound"
    );
}

#[test]
fn a_timer_that_last_fired_longer_ago_than_its_schedule_allows_is_stale() {
    let _turn = serial();
    // issues: 2 consecutive 12 h gaps and the 10 min delay: 24h10m.
    let fired = |seconds_ago: i64| Show {
        last_trigger: Some(EPOCH - seconds_ago),
        ..Show::healthy("10min")
    };
    let fx = Fx::overdue_fx("overdue-stale");
    fx.timer_with("issues", "*-*-* 06,18:00:00", 12 * 3600, "1h", &fired(24 * 3600 + 601));
    fx.last_ran("issues", 100);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(
        fx.first_report_line(),
        "> issues: timer maintainer@fx-issues.timer last fired 24h10m ago, limit 24h10m (2 firings of the schedule plus 0h10m RandomizedDelaySec)"
    );
    assert_eq!(fx.overdue_popups().len(), 1);
    let fx = Fx::overdue_fx("overdue-not-stale");
    fx.timer_with("issues", "*-*-* 06,18:00:00", 12 * 3600, "1h", &fired(24 * 3600 + 600));
    fx.last_ran("issues", 100);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.first_report_line(), "# report");
}

#[test]
fn the_last_check_is_named_on_a_finding_and_a_fresh_check_does_not_excuse_an_old_success() {
    let _turn = serial();
    let fx = Fx::overdue_fx("overdue-checked");
    fx.last_ran("issues", 272_160);
    std::fs::write(fx.state.join("state/checked-issues.json"), "{}\n").unwrap();
    set_mtime(&fx.state.join("state/checked-issues.json"), 7200);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.first_report_line(), format!("> {ISSUES_LATE}; last check 2h00m ago"));
    // A check beside a success that is on time changes nothing.
    let fx = Fx::overdue_fx("overdue-checked-fresh");
    fx.last_ran("issues", 3600);
    std::fs::write(fx.state.join("state/checked-issues.json"), "{}\n").unwrap();
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.first_report_line(), "# report");
}

#[test]
fn without_a_user_session_nothing_is_judged_and_systemd_is_asked_nothing_more() {
    let _turn = serial();
    // The default world answers `show-environment` with a failure.
    let fx = Fx::new("overdue-no-session");
    fx.established();
    fx.write_report();
    fx.last_ran("issues", 272_160);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.calls_of("systemctl env").len(), 1);
    // The overdue check read no clock: the three `date +%s` are the lock deadline and the spend
    // guard's two, before and after the agent.
    assert!(fx.keys().iter().all(|key| !key.starts_with("systemctl timer")));
    assert_eq!(fx.keys().iter().filter(|key| *key == "date +%s").count(), 3);
    assert!(fx.overdue_popups().is_empty());
    assert_eq!(fx.first_report_line(), "# report");
    // No systemctl on the search path: not even the session is asked.
    let mut fx = Fx::new("overdue-no-systemctl");
    std::fs::remove_file(fx.home.join(".local/bin/systemctl")).unwrap();
    // `flock` is required to run, so the fixture keeps one on the path it builds.
    let flock = fx.home.join(".local/bin/flock");
    std::fs::write(&flock, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&flock, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    fx.set("PATH", "/nonexistent-bin");
    fx.established();
    fx.write_report();
    fx.last_ran("issues", 272_160);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}{}", out.stdout, out.stderr);
    assert!(fx.calls_of("systemctl env").is_empty());
    assert!(fx.overdue_popups().is_empty());
}

// ----- what the machine allows a run (magent#361) ---------------------------------------------------
//
// The expected hashes are FNV-1a of "fx/review" and "fx/issues", computed in Python apart from the
// program: 4277875016 and 1116655708. The offset of a catch-up is the hash modulo the spread + 1
// and the slot a run queues on is the hash modulo the slots, plus one.

const GIB_KIB: u64 = 1_048_576;
/// 4277875016 % 4105 and 1116655708 % 4105.
const REVIEW_OFFSET: &str = "1151";
const ISSUES_OFFSET: &str = "1293";

impl Fx {
    /// The directory the host slots live in: no `XDG_RUNTIME_DIR`, so under the home.
    fn slot_dir(&self) -> PathBuf {
        self.home.join(".local/state/maintainer-host")
    }

    /// What `claude` was asked for: a run that never started its backend has none.
    fn backend_ran(&self) -> bool {
        !self.calls_of("claude").is_empty()
    }

    fn make_storage(&self) -> PathBuf {
        let storage = self.home.join(".local/share/containers/storage");
        std::fs::create_dir_all(&storage).unwrap();
        storage
    }

    /// A host with no podman on its path. The fixture keeps a `flock` and a `systemctl` on the
    /// path it builds, because the run needs the one and the overdue check asks for the other.
    fn without_podman(&mut self) {
        std::fs::remove_file(self.home.join(".local/bin/podman")).unwrap();
        let flock = self.home.join(".local/bin/flock");
        std::fs::write(&flock, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&flock, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        self.set("PATH", "/nonexistent-bin");
    }

    /// The messages the helper was asked to record, in order.
    fn recorded_failures(&self) -> Vec<String> {
        self.helper_args("failed").into_iter().map(|args| args[2].clone()).collect()
    }

    fn notified(&self, urgency: &str) -> usize {
        self.calls_of("notify-send").iter().filter(|call| call.argv[2] == urgency).count()
    }

    /// The arguments of every `flock` call that was not the profile lock, as the bash stub logs
    /// them: `-n 8`, `-w 3600 8`.
    fn flock_args(&self, fd: &str) -> Vec<String> {
        self.calls_of(&format!("flock {fd}")).iter().map(|call| call.argv[1..].join(" ")).collect()
    }

    fn df_probes(&self) -> Vec<String> {
        self.calls_of("df").iter().map(|call| call.argv[1..].join(" ")).collect()
    }
}

/// Records, at every call of the helper's `run-lease`, whether the descriptor of the last host slot
/// still names its file. The first call is before the slot is taken and records nothing; the last
/// is the one that clears the lease.
fn watch_the_slot(fx: &Fx) -> Arc<Mutex<Vec<bool>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (record, slots) = (Arc::clone(&seen), Arc::clone(&fx.slots));
    fx.world.on_call(
        "maintainer run-lease",
        Box::new(move || {
            if let Some(slot) = slots.lock().unwrap().last().cloned() {
                let open = std::fs::read_link(format!("/proc/self/fd/{}", slot.fd)).ok()
                    == Some(slot.path);
                record.lock().unwrap().push(open);
            }
        }),
    );
    seen
}

// ----- the host slot ----------------------------------------------------------------------------

#[test]
fn a_run_takes_slot_1_after_the_profile_lock_and_the_lease_and_holds_it_to_the_end() {
    let _turn = serial();
    let fx = Fx::new("slot-taken");
    let seen = watch_the_slot(&fx);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(fx.flock_args("9"), ["-w 3600 9"]);
    assert_eq!(fx.flock_args("8"), ["-n 8"]);
    let slots = fx.slots.lock().unwrap().clone();
    assert_eq!(slots.len(), 1, "{slots:?}");
    assert_eq!(slots[0].path, fx.slot_dir().join("host-run.1.lock").canonicalize().unwrap());
    // Two lease calls come after the slot: the one that adds the run id and the one that clears.
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen.iter().all(|open| *open), "the slot was released before a lease call: {seen:?}");
}

#[test]
fn the_host_slot_is_held_until_the_scrub_has_finished_when_the_pass_panics() {
    let _turn = serial();
    let fx = Fx::new("slot-held-panic");
    let seen = watch_the_slot(&fx);
    fx.world.set_agent(Box::new(|_| panic!("the agent blew up")));
    let outcome =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fx.run(&["fx", "review"])));
    assert!(outcome.is_err());
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen.iter().all(|open| *open), "the slot was released early: {seen:?}");
}

#[test]
fn the_host_slot_goes_under_the_runtime_directory_when_there_is_one() {
    let _turn = serial();
    let mut fx = Fx::new("slot-xdg");
    let runtime = fx.root.join("run-user");
    std::fs::create_dir_all(&runtime).unwrap();
    fx.set("XDG_RUNTIME_DIR", &runtime.to_string_lossy());
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let slots = fx.slots.lock().unwrap().clone();
    assert_eq!(slots.len(), 1);
    assert_eq!(
        slots[0].path,
        runtime.join("maintainer-host/host-run.1.lock").canonicalize().unwrap()
    );
    assert!(!fx.slot_dir().exists(), "the slot directory was made under the home as well");
}

#[test]
fn a_busy_slot_makes_the_run_wait_for_it_with_what_is_left_of_the_lock_wait_and_then_run() {
    let _turn = serial();
    let fx = Fx::new("slot-wait");
    fx.world.queue("flock 8", vec![reply(1, ""), reply(0, "")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(fx.flock_args("8"), ["-n 8", "-w 3600 8"]);
    assert!(fx.backend_ran());
    // The slot was released before the file was opened again: the descriptor is one number.
    let slots = fx.slots.lock().unwrap().clone();
    assert_eq!(slots.len(), 2, "{slots:?}");
    assert!(slots.iter().all(|slot| slot.held_before == 0), "{slots:?}");
    assert!(
        fx.read_log()
            .contains("host slots busy (HOST_MAX_RUNS=1): waiting for a host slot, up to 3600s\n"),
        "{}",
        fx.read_log()
    );
}

#[test]
fn a_slot_busy_for_the_whole_lock_wait_ends_in_75_with_a_transient_record_and_no_backend() {
    let _turn = serial();
    let fx = Fx::new("slot-timeout");
    fx.world.fix("flock 8", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    let msg = "another run held the host slot for over 3600s (HOST_MAX_RUNS=1), so this one never started";
    assert_eq!(out.rc, 75);
    assert_eq!(out.stderr, format!("{msg}\n"));
    assert_eq!(fx.flock_args("8"), ["-n 8", "-w 3600 8"]);
    assert!(!fx.backend_ran());
    assert!(fx.calls_of("gh api user").is_empty(), "GitHub was asked while the run had no slot");
    assert!(fx.helper_args("start").is_empty());
    assert_eq!(fx.recorded_failures(), [msg]);
    assert_eq!((fx.notified("low"), fx.notified("critical")), (1, 0));
    let toast = fx.calls_of("notify-send").remove(0);
    assert_eq!(toast.argv[5], "maintainer · fx review · will retry");
}

#[test]
fn with_two_slots_a_busy_first_one_sends_the_run_to_the_second() {
    let _turn = serial();
    let fx = Fx::new("slot-second");
    fx.profile_add("HOST_MAX_RUNS=2");
    fx.world.queue("flock 8", vec![reply(1, "")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(fx.flock_args("8"), ["-n 8", "-n 8"]);
    let names: Vec<String> = fx
        .slots
        .lock()
        .unwrap()
        .iter()
        .map(|slot| slot.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["host-run.1.lock", "host-run.2.lock"]);
    assert!(fx.slots.lock().unwrap().iter().all(|slot| slot.held_before == 0));
}

#[test]
fn when_every_slot_is_busy_the_run_queues_on_the_slot_its_name_hashes_to() {
    let _turn = serial();
    let fx = Fx::new("slot-all-busy");
    fx.profile_add("HOST_MAX_RUNS=3");
    fx.world.queue("flock 8", vec![reply(1, ""), reply(1, ""), reply(1, ""), reply(0, "")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(fx.flock_args("8"), ["-n 8", "-n 8", "-n 8", "-w 3600 8"]);
    // 4277875016 % 3 + 1.
    let last = fx.slots.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last.path, fx.slot_dir().join("host-run.3.lock").canonicalize().unwrap());
    // The other task hashes elsewhere: 1116655708 % 3 + 1 = 2.
    let fx = Fx::new("slot-all-busy-issues");
    fx.profile_add("HOST_MAX_RUNS=3");
    fx.world.queue("flock 8", vec![reply(1, ""), reply(1, ""), reply(1, ""), reply(0, "")]);
    assert_eq!(fx.run(&["fx", "issues"]).rc, 0);
    let last = fx.slots.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last.path, fx.slot_dir().join("host-run.2.lock").canonicalize().unwrap());
}

#[test]
fn the_wait_for_the_slot_spends_what_is_left_of_the_lock_wait_after_the_profile_lock() {
    let _turn = serial();
    let fx = Fx::new("slot-budget");
    // The deadline is read before the profile lock, the spend guard reads the clock for its own
    // call, and the remaining time is read after the slot is busy: 1000 s went by in all.
    fx.world.queue(
        "date +%s",
        vec![
            reply(0, &format!("{EPOCH}\n")),
            reply(0, &format!("{EPOCH}\n")),
            reply(0, &format!("{}\n", EPOCH + 1000)),
        ],
    );
    fx.world.queue("flock 8", vec![reply(1, ""), reply(0, "")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(fx.flock_args("8"), ["-n 8", "-w 2600 8"]);
    assert!(fx.read_log().contains("waiting for a host slot, up to 2600s\n"));
}

#[test]
fn a_lock_wait_already_spent_on_the_profile_lock_leaves_no_wait_for_the_slot() {
    let _turn = serial();
    let fx = Fx::new("slot-spent");
    fx.world.queue(
        "date +%s",
        vec![
            reply(0, &format!("{EPOCH}\n")),
            reply(0, &format!("{EPOCH}\n")),
            reply(0, &format!("{}\n", EPOCH + 4000)),
        ],
    );
    fx.world.fix("flock 8", reply(1, ""));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert_eq!(fx.flock_args("8"), ["-n 8"], "a wait was asked for with no time left");
    assert!(out.stderr.contains("another run held the host slot for over 3600s"));
    assert!(fx.read_log().contains("waiting for a host slot, up to 0s\n"));
    assert!(!fx.backend_ran());
}

#[test]
fn a_host_max_runs_that_is_not_a_whole_number_of_at_least_one_refuses_before_anything_locks() {
    let _turn = serial();
    for bad in ["0", "x", "1.5", "-1", "01", ""] {
        let fx = Fx::new("slot-bad-count");
        fx.profile_add(&format!("HOST_MAX_RUNS={bad}"));
        let out = fx.run(&["fx", "review"]);
        assert_eq!(out.rc, 1, "{bad:?}: {}", out.stderr);
        assert!(
            out.stderr.contains(&format!(
                "HOST_MAX_RUNS='{bad}' is not a whole number of at least 1; set it in profile.env"
            )),
            "{bad:?}: {}",
            out.stderr
        );
        assert!(!fx.backend_ran());
        assert!(fx.calls_of("flock 9").is_empty() && fx.calls_of("flock 8").is_empty(), "{bad:?}");
        assert!(!fx.state.join("run.lock").exists(), "{bad:?}: the run lock was opened");
        assert_eq!(fx.recorded_failures().len(), 1, "{bad:?}");
        assert_eq!(fx.notified("critical"), 1, "{bad:?}");
    }
}

#[test]
fn a_bad_host_limit_is_refused_before_the_check_for_flock() {
    let _turn = serial();
    // The control: with nothing wrong with the limits, a host without flock on its path says so.
    let mut control = Fx::new("limit-flock-control");
    control.set("PATH", "/nonexistent-bin");
    let out = control.run(&["fx", "review"]);
    assert_eq!(out.rc, 1, "{}", out.stderr);
    assert!(out.stderr.contains("flock is required to run"), "{}", out.stderr);
    // The same host with a limit that is not a number: the limit is the first thing refused.
    let mut fx = Fx::new("limit-before-flock");
    fx.profile_add("HOST_MAX_RUNS=x");
    fx.set("PATH", "/nonexistent-bin");
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1, "{}", out.stderr);
    assert!(out.stderr.contains("HOST_MAX_RUNS='x' is not a whole number"), "{}", out.stderr);
    assert!(!out.stderr.contains("flock is required"), "{}", out.stderr);
}

#[test]
fn a_preview_takes_no_slot_and_makes_no_slot_directory() {
    let _turn = serial();
    let fx = Fx::new("slot-preview");
    fx.world.fix("flock 8", reply(1, ""));
    let out = fx.run(&["--show-prompt", "fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert!(fx.calls_of("flock 8").is_empty() && fx.calls_of("df").is_empty());
    assert!(fx.slots.lock().unwrap().is_empty());
    assert!(!fx.slot_dir().exists());
}

#[test]
fn a_preview_does_not_check_the_host_limits() {
    let _turn = serial();
    let fx = Fx::new("slot-preview-bad");
    fx.profile_add("HOST_MAX_RUNS=x");
    fx.profile_add("MIN_FREE_GIB=x");
    fx.profile_add("CATCHUP_SPREAD_SECONDS=x");
    let out = fx.run(&["--show-prompt", "fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
}

#[test]
fn a_run_the_second_gate_skips_takes_no_slot() {
    let _turn = serial();
    let fx = Fx::new("slot-after-gate");
    fx.last_ran("review", 72_000);
    let stamp = fx.state.join("state/last-review.json");
    fx.world.on_call(
        "flock 9",
        Box::new(move || {
            let now = std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(EPOCH).unwrap());
            std::fs::File::options().write(true).open(&stamp).unwrap().set_modified(now).unwrap();
        }),
    );
    let out = fx.run(&["fx", "review"]);
    assert!(out.stdout.contains("after waiting for the lock"), "{}", out.stdout);
    assert!(fx.calls_of("flock 8").is_empty());
    assert!(fx.slots.lock().unwrap().is_empty());
    assert!(fx.calls_of("df").is_empty());
}

#[test]
fn a_slot_file_that_cannot_be_opened_refuses_the_run_and_names_the_file_and_the_reason() {
    let _turn = serial();
    let mut fx = Fx::new("slot-open-fails");
    fx.slot_fails = Some(LockOpenError::Open("Is a directory".to_string()));
    let out = fx.run(&["fx", "review"]);
    let file = fx.slot_dir().join("host-run.1.lock");
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.contains(&format!("{}: Is a directory\n", file.display())),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr.contains(&format!(
            "cannot open {} for the host slot; refusing to run\n",
            file.display()
        )),
        "{}",
        out.stderr
    );
    assert!(fx.calls_of("flock 8").is_empty(), "flock was asked for a slot that never opened");
    assert!(!fx.backend_ran());
}

// Plan decision P361-fd8: a descriptor 8 the run did not open is a refusal where the bash replaces it.
#[test]
fn a_descriptor_8_that_is_already_open_refuses_the_run_plan_decision_p361_fd8() {
    let _turn = serial();
    let mut fx = Fx::new("slot-fd8-taken");
    fx.slot_fails = Some(LockOpenError::FdTaken(8));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.contains("file descriptor 8 is already open in this process"),
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("for the host slot; refusing to run"));
    assert!(!fx.backend_ran());
}

#[test]
fn a_slot_directory_that_cannot_be_made_refuses_the_run() {
    let _turn = serial();
    let mut fx = Fx::new("slot-mkdir-fails");
    // A file where the runtime directory should be.
    let blocker = fx.root.join("not-a-dir");
    std::fs::write(&blocker, "x").unwrap();
    fx.set("XDG_RUNTIME_DIR", &blocker.to_string_lossy());
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.contains(&format!(
            "cannot create {}/maintainer-host for the host slots; refusing to run\n",
            blocker.display()
        )),
        "{}",
        out.stderr
    );
    assert!(fx.slots.lock().unwrap().is_empty());
    assert!(!fx.backend_ran());
}

// ----- the cadence gate in seconds, with the timer's jitter ---------------------------------------------

const JITTER: &str = "RandomizedDelayUSec=5min\nAccuracyUSec=1min\n";

fn two_hour_gate(tag: &str, age: i64, jitter: Option<&str>) -> (Fx, Out) {
    let fx = Fx::new(tag);
    fx.profile_add("MIN_HOURS_review=2");
    if let Some(text) = jitter {
        fx.world.fix("systemctl delay", reply(0, text));
    }
    fx.last_ran("review", age);
    let out = fx.run(&["fx", "review"]);
    (fx, out)
}

const SKIP_1_OF_2: &str =
    "skipped: review last ran 1h ago, minimum is 2h (MAINTAINER_FORCE=1 overrides)\n";

#[test]
fn a_two_hour_minimum_runs_at_1h56_inside_the_timers_delay_and_accuracy() {
    let _turn = serial();
    let (fx, out) = two_hour_gate("gate-2h-1h56", 6960, Some(JITTER));
    assert_eq!((out.rc, out.stdout.as_str()), (0, ""), "{}", out.stderr);
    assert_eq!(fx.helper_args("start").len(), 1);
}

#[test]
fn a_two_hour_minimum_skips_at_1h40() {
    let _turn = serial();
    let (fx, out) = two_hour_gate("gate-2h-1h40", 6000, Some(JITTER));
    assert_eq!((out.rc, out.stdout.as_str()), (0, SKIP_1_OF_2));
    assert!(fx.helper_args("start").is_empty());
}

#[test]
fn the_gate_runs_at_the_minimum_less_the_delay_and_the_accuracy_and_skips_one_second_short_of_that()
{
    let _turn = serial();
    let (fx, out) = two_hour_gate("gate-6840", 6840, Some(JITTER));
    assert_eq!((out.rc, out.stdout.as_str()), (0, ""));
    assert_eq!(fx.helper_args("start").len(), 1);
    let (fx, out) = two_hour_gate("gate-6839", 6839, Some(JITTER));
    assert_eq!((out.rc, out.stdout.as_str()), (0, SKIP_1_OF_2));
    assert!(fx.helper_args("start").is_empty());
}

#[test]
fn a_timer_that_cannot_be_read_has_no_jitter_so_the_gate_holds_at_the_full_minimum() {
    let _turn = serial();
    let (fx, out) = two_hour_gate("gate-unreadable", 6960, None);
    assert_eq!((out.rc, out.stdout.as_str()), (0, SKIP_1_OF_2));
    assert!(fx.helper_args("start").is_empty());
}

#[test]
fn the_timers_accuracy_counts_on_its_own_and_an_unreadable_one_counts_as_nothing() {
    let _turn = serial();
    let only_accuracy = "AccuracyUSec=1min\n";
    let (fx, out) = two_hour_gate("gate-acc-7140", 7140, Some(only_accuracy));
    assert_eq!((out.rc, out.stdout.as_str()), (0, ""));
    assert_eq!(fx.helper_args("start").len(), 1);
    let (_fx, out) = two_hour_gate("gate-acc-7139", 7139, Some(only_accuracy));
    assert_eq!(out.stdout, SKIP_1_OF_2);
    // The delay alone, with no accuracy line: 7140 is 60 s short and the delay is 300 s.
    let (_fx, out) = two_hour_gate("gate-delay-only", 6900, Some("RandomizedDelayUSec=5min\n"));
    assert_eq!(out.stdout, "");
}

// ----- the catch-up spread ------------------------------------------------------------------------------

fn fired_late(fx: &mut Fx, seconds: i64) {
    fx.set("TRIGGER_TIMER_REALTIME_USEC", &((EPOCH - seconds) * 1_000_000).to_string());
}

fn sleeps(fx: &Fx) -> Vec<String> {
    fx.calls_of("sleep").iter().map(|call| call.argv[1..].join(" ")).collect()
}

fn catchup_fx(tag: &str, spread: &str, late: Option<i64>, jitter: Option<&str>) -> Fx {
    let mut fx = Fx::new(tag);
    fx.profile_add(&format!("CATCHUP_SPREAD_SECONDS={spread}"));
    if let Some(text) = jitter {
        fx.world.fix("systemctl delay", reply(0, text));
    }
    if let Some(late) = late {
        fired_late(&mut fx, late);
    }
    fx
}

#[test]
fn a_timer_that_fired_an_hour_late_makes_the_run_wait_a_fixed_offset_inside_the_spread() {
    let _turn = serial();
    let fx = catchup_fx("spread-late", "4104", Some(3600), Some(JITTER));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(sleeps(&fx), [REVIEW_OFFSET]);
    assert!(fx.read_log().contains(&format!("catch-up: the timer fired 3600s late; waiting {REVIEW_OFFSET}s so the tasks of a resume do not start together\n")));
    assert!(fx.backend_ran());
    // The clock and the timer are read, the run waits, and only then are the deadline read and
    // the profile lock asked for.
    let keys = fx.keys();
    let sleep = keys.iter().position(|key| key == "sleep").unwrap();
    assert_eq!(
        keys[sleep - 2..sleep + 3],
        ["date +%s", "systemctl delay", "sleep", "date +%s", "flock 9"]
    );
}

#[test]
fn a_timer_within_its_jitter_of_the_set_time_waits_for_nothing() {
    let _turn = serial();
    for (late, wait) in [(50, false), (360, false), (361, true)] {
        let fx = catchup_fx("spread-threshold", "4104", Some(late), Some(JITTER));
        assert_eq!(fx.run(&["fx", "review"]).rc, 0);
        let want: Vec<&str> = if wait { vec![REVIEW_OFFSET] } else { Vec::new() };
        assert_eq!(sleeps(&fx), want, "{late} s late");
    }
}

#[test]
fn a_run_no_timer_started_and_a_spread_of_zero_wait_for_nothing_and_ask_nothing() {
    let _turn = serial();
    let fx = catchup_fx("spread-manual", "4104", None, Some(JITTER));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(sleeps(&fx).is_empty());
    assert!(fx.calls_of("systemctl delay").is_empty(), "the timer was asked about a manual run");
    let fx = catchup_fx("spread-off", "0", Some(7200), Some(JITTER));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(sleeps(&fx).is_empty());
    assert!(fx.calls_of("systemctl delay").is_empty(), "the timer was asked with the spread off");
}

#[test]
fn a_trigger_time_that_is_not_digits_is_no_trigger() {
    let _turn = serial();
    for bad in ["", "soon", "-5", "1.5", "17e9"] {
        let mut fx = catchup_fx("spread-bad-trigger", "4104", None, Some(JITTER));
        fx.set("TRIGGER_TIMER_REALTIME_USEC", bad);
        assert_eq!(fx.run(&["fx", "review"]).rc, 0, "{bad:?}");
        assert!(sleeps(&fx).is_empty(), "{bad:?}");
    }
}

#[test]
fn the_offset_depends_on_the_profile_and_the_task() {
    let _turn = serial();
    let fx = catchup_fx("spread-issues", "4104", Some(3600), Some(JITTER));
    assert_eq!(fx.run(&["fx", "issues"]).rc, 0);
    assert_eq!(sleeps(&fx), [ISSUES_OFFSET]);
    assert_ne!(REVIEW_OFFSET, ISSUES_OFFSET, "the two tasks share an offset: nothing is hashed");
}

#[test]
fn a_timer_that_cannot_be_read_is_judged_by_systemds_default_accuracy_of_60_seconds() {
    let _turn = serial();
    for (late, wait) in [(60, false), (61, true)] {
        let fx = catchup_fx("spread-unreadable", "4104", Some(late), None);
        assert_eq!(fx.run(&["fx", "review"]).rc, 0);
        let want: Vec<&str> = if wait { vec![REVIEW_OFFSET] } else { Vec::new() };
        assert_eq!(sleeps(&fx), want, "{late} s late");
    }
    // An accuracy the timer does state counts as stated: 0 here, so 301 s is already late.
    let fx = catchup_fx(
        "spread-acc-zero",
        "4104",
        Some(301),
        Some("RandomizedDelayUSec=5min\nAccuracyUSec=0\n"),
    );
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(sleeps(&fx), [REVIEW_OFFSET]);
}

#[test]
fn a_run_the_cadence_gate_skips_does_not_wait_first() {
    let _turn = serial();
    let fx = catchup_fx("spread-gate-first", "4104", Some(3600), Some(JITTER));
    fx.last_ran("review", 3600);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(
        out.stdout,
        "skipped: review last ran 1h ago, minimum is 6h (MAINTAINER_FORCE=1 overrides)\n"
    );
    assert!(sleeps(&fx).is_empty());
}

#[test]
fn a_catchup_spread_that_is_not_a_whole_number_refuses_the_run() {
    let _turn = serial();
    for bad in ["x", "-1", "1.5", ""] {
        let fx = catchup_fx("spread-bad", bad, Some(3600), Some(JITTER));
        let out = fx.run(&["fx", "review"]);
        assert_eq!(out.rc, 1, "{bad:?}");
        assert!(
            out.stderr.contains(&format!(
                "CATCHUP_SPREAD_SECONDS='{bad}' is not a whole number of seconds; set it in profile.env"
            )),
            "{bad:?}: {}",
            out.stderr
        );
        assert!(!fx.backend_ran() && sleeps(&fx).is_empty(), "{bad:?}");
    }
}

// ----- the disk floor ---------------------------------------------------------------------------------

fn low(avail_gib: u64, mount: &str) -> Reply {
    reply(0, &df_text(avail_gib * GIB_KIB, mount))
}

#[test]
fn with_room_on_all_three_paths_the_run_starts_and_df_is_asked_for_each_in_order() {
    let _turn = serial();
    let fx = Fx::new("disk-ample");
    let storage = fx.make_storage();
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(
        fx.df_probes(),
        [
            format!("-Pk -- {}", fx.state.display()),
            format!("-Pk -- {}", storage.display()),
            format!("-Pk -- {}", fx.root.join("tmp").display()),
        ]
    );
    assert!(fx.backend_ran());
}

#[test]
fn df_is_asked_about_the_nearest_directory_that_exists_when_the_storage_has_never_been_used() {
    let _turn = serial();
    let fx = Fx::new("disk-ancestor");
    // `.local/share` does not exist in the fixture, so the storage is asked through `.local`.
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.df_probes()[1], format!("-Pk -- {}", fx.home.join(".local").display()));
}

#[test]
fn a_state_directory_below_the_floor_stops_the_run_before_the_backend_and_names_the_mount() {
    let _turn = serial();
    let fx = Fx::new("disk-state-low");
    fx.world.queue("df", vec![low(3, "/mnt/state")]);
    let out = fx.run(&["fx", "review"]);
    let msg = format!(
        "disk floor: only 3.0 GiB free on /mnt/state (the state directory {}), below MIN_FREE_GIB=10; no run started",
        fx.state.display()
    );
    assert_eq!(out.rc, 75);
    assert_eq!(out.stderr, format!("{msg}\n"));
    assert_eq!(fx.recorded_failures(), [msg]);
    assert_eq!((fx.notified("low"), fx.notified("critical")), (1, 0));
    assert!(!fx.backend_ran());
    // Nothing asks GitHub or refreshes the checkout once the floor has stopped the run.
    assert!(fx.calls_of("gh api user").is_empty() && fx.calls_of("gh auth switch").is_empty());
    assert!(fx.helper_args("start").is_empty());
    assert_eq!(
        fx.df_probes().len(),
        1,
        "the later paths were asked after the first stopped the run"
    );
}

#[test]
fn the_podman_storage_and_the_temporary_directory_below_the_floor_stop_the_run() {
    let _turn = serial();
    let fx = Fx::new("disk-podman-low");
    let storage = fx.make_storage();
    fx.world.queue("df", vec![low(50, "/"), low(2, "/mnt/containers")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(
        out.stderr.contains(&format!(
            "disk floor: only 2.0 GiB free on /mnt/containers (the podman storage {}), below MIN_FREE_GIB=10; no run started",
            storage.display()
        )),
        "{}",
        out.stderr
    );
    assert!(!fx.backend_ran());
    let fx = Fx::new("disk-tmp-low");
    fx.world.queue("df", vec![low(50, "/"), low(50, "/"), reply(0, &df_text(GIB_KIB / 2, "/tmp"))]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(
        out.stderr.contains(&format!(
            "disk floor: only 0.5 GiB free on /tmp (the temporary directory {}), below MIN_FREE_TMP_GIB=1; no run started",
            fx.root.join("tmp").display()
        )),
        "{}",
        out.stderr
    );
    assert!(!fx.backend_ran());
}

// 2026-12-08 21:13 and 21:20: two review runs were refused with 4.3 and 4.4 GiB free on /tmp, a
// 16 GB RAM tmpfs, because TMPDIR was held to the 10 GiB that the state directory and the podman
// storage need. A run keeps scratch there, not images and cargo targets.
#[test]
fn four_point_three_gib_on_the_temporary_directory_is_above_its_floor_and_below_min_free_gib() {
    let _turn = serial();
    let fx = Fx::new("disk-tmp-between");
    fx.world.queue(
        "df",
        vec![low(50, "/"), low(50, "/"), reply(0, &df_text(43 * GIB_KIB / 10, "/tmp"))],
    );
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert!(fx.backend_ran());
}

#[test]
fn one_kib_below_the_temporary_floor_stops_the_run_and_exactly_the_floor_lets_it_start() {
    let _turn = serial();
    let fx = Fx::new("disk-tmp-below");
    fx.world.queue("df", vec![low(50, "/"), low(50, "/"), reply(0, &df_text(GIB_KIB - 1, "/tmp"))]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(out.stderr.contains("disk floor: only 1.0 GiB free on /tmp"), "{}", out.stderr);
    assert!(!fx.backend_ran());
    let fx = Fx::new("disk-tmp-exact");
    fx.world.queue("df", vec![low(50, "/"), low(50, "/"), reply(0, &df_text(GIB_KIB, "/tmp"))]);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.backend_ran());
}

#[test]
fn the_temporary_floor_is_the_profiles_min_free_tmp_gib_and_the_state_floor_stays_its_own() {
    let _turn = serial();
    let fx = Fx::new("disk-tmp-profile-floor");
    fx.profile_add("MIN_FREE_TMP_GIB=40");
    fx.world.queue("df", vec![low(50, "/"), low(50, "/"), low(30, "/tmp")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(
        out.stderr.contains(&format!(
            "disk floor: only 30.0 GiB free on /tmp (the temporary directory {}), below MIN_FREE_TMP_GIB=40; no run started",
            fx.root.join("tmp").display()
        )),
        "{}",
        out.stderr
    );
    let fx = Fx::new("disk-state-own-floor");
    fx.profile_add("MIN_FREE_TMP_GIB=1");
    fx.world.queue("df", vec![low(3, "/mnt/state")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(out.stderr.contains("below MIN_FREE_GIB=10; no run started"), "{}", out.stderr);
}

#[test]
fn a_min_free_tmp_gib_that_is_not_a_whole_number_of_at_least_one_refuses_the_run() {
    let _turn = serial();
    for bad in ["x", "0", "-5", "1.5", "010", ""] {
        let fx = Fx::new("disk-bad-tmp-floor");
        fx.profile_add(&format!("MIN_FREE_TMP_GIB={bad}"));
        let out = fx.run(&["fx", "review"]);
        assert_eq!(out.rc, 1, "{bad:?}");
        assert!(
            out.stderr.contains(&format!(
                "MIN_FREE_TMP_GIB='{bad}' is not a whole number of at least 1; set it in profile.env"
            )),
            "{bad:?}: {}",
            out.stderr
        );
        assert!(!fx.backend_ran() && fx.calls_of("df").is_empty(), "{bad:?}");
    }
}

#[test]
fn a_min_free_tmp_gib_above_the_cap_refuses_the_run_with_64() {
    let _turn = serial();
    for big in ["9999999999999", "1000000"] {
        let fx = Fx::new("disk-big-tmp-floor");
        fx.profile_add(&format!("MIN_FREE_TMP_GIB={big}"));
        let out = fx.run(&["fx", "review"]);
        assert_eq!(out.rc, 64, "{big:?}");
        assert!(
            out.stderr.contains(&format!(
                "MIN_FREE_TMP_GIB='{big}' is above 999999, the largest floor accepted (GiB); set it in profile.env"
            )),
            "{big:?}: {}",
            out.stderr
        );
        assert!(!fx.backend_ran() && fx.calls_of("df").is_empty(), "{big:?}");
    }
}

fn the_refused_runs_log(fx: &Fx) -> String {
    std::fs::read_to_string(fx.logs().join(format!("{STAMP}-review.log"))).unwrap()
}

#[test]
fn a_refusal_logs_the_four_largest_entries_of_the_mount_the_directory_itself_left_out() {
    let _turn = serial();
    let fx = Fx::new("disk-hogs");
    let tmp = fx.root.join("tmp").display().to_string();
    fx.world.queue("df", vec![low(50, "/"), low(50, "/"), reply(0, &df_text(GIB_KIB / 2, "/tmp"))]);
    fx.world.fix(
        "du",
        reply(
            0,
            &format!(
                "13631488\t{tmp}\n4194304\t{tmp}/ev-large\n3145728\t{tmp}/claude-1000\n3145728\t{tmp}/aaa-tie\n2097152\t{tmp}/fourth\n1024\t{tmp}/small\n"
            ),
        ),
    );
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(
        the_refused_runs_log(&fx).contains(&format!(
            "largest under {tmp}: 4.0 GiB {tmp}/ev-large, 3.0 GiB {tmp}/aaa-tie, 3.0 GiB {tmp}/claude-1000, 2.0 GiB {tmp}/fourth\n"
        )),
        "{}",
        the_refused_runs_log(&fx)
    );
    let calls = fx.calls_of("du");
    assert_eq!(calls.len(), 1, "du is asked once, for the mount that is short");
    assert_eq!(calls[0].argv, ["timeout", "10", "du", "-xk", "--max-depth=1", "--", tmp.as_str()]);
    assert!(out.stderr.contains("below MIN_FREE_TMP_GIB=1; no run started"), "{}", out.stderr);
}

#[test]
fn a_du_that_exits_1_on_an_unreadable_subdirectory_is_still_read_and_one_that_says_nothing_adds_no_line()
 {
    let _turn = serial();
    let fx = Fx::new("disk-hogs-rc1");
    let tmp = fx.root.join("tmp").display().to_string();
    fx.world.queue("df", vec![low(50, "/"), low(50, "/"), reply(0, &df_text(GIB_KIB / 2, "/tmp"))]);
    fx.world.fix("du", reply(1, &format!("2097152\t{tmp}\n2097152\t{tmp}/readable\n")));
    assert_eq!(fx.run(&["fx", "review"]).rc, 75);
    assert!(
        the_refused_runs_log(&fx)
            .contains(&format!("largest under {tmp}: 2.0 GiB {tmp}/readable\n"))
    );
    let fx = Fx::new("disk-hogs-silent");
    fx.world.queue("df", vec![low(50, "/"), low(50, "/"), reply(0, &df_text(GIB_KIB / 2, "/tmp"))]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(!the_refused_runs_log(&fx).contains("largest under"));
    assert!(out.stderr.contains("below MIN_FREE_TMP_GIB=1; no run started"), "{}", out.stderr);
}

#[test]
fn one_kib_below_the_floor_stops_the_run_and_exactly_the_floor_lets_it_start() {
    let _turn = serial();
    let fx = Fx::new("disk-below");
    fx.world.queue("df", vec![reply(0, &df_text(10 * GIB_KIB - 1, "/mnt/state"))]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(out.stderr.contains("disk floor: only 10.0 GiB free on /mnt/state"), "{}", out.stderr);
    assert!(!fx.backend_ran());
    let fx = Fx::new("disk-exact");
    fx.world.queue("df", vec![reply(0, &df_text(10 * GIB_KIB, "/mnt/state"))]);
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.backend_ran());
}

#[test]
fn the_floor_is_the_profiles_min_free_gib() {
    let _turn = serial();
    let fx = Fx::new("disk-profile-floor");
    fx.profile_add("MIN_FREE_GIB=40");
    fx.world.queue("df", vec![low(30, "/mnt/state")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(
        out.stderr.contains(&format!(
            "disk floor: only 30.0 GiB free on /mnt/state (the state directory {}), below MIN_FREE_GIB=40",
            fx.state.display()
        )),
        "{}",
        out.stderr
    );
}

#[test]
fn a_host_with_no_podman_has_no_podman_storage_to_check() {
    let _turn = serial();
    let mut fx = Fx::new("disk-no-podman");
    fx.make_storage();
    fx.without_podman();
    assert_eq!(fx.run(&["fx", "review"]).rc, 0, "{}", fx.read_log());
    let probes = fx.df_probes();
    assert_eq!(probes.len(), 2, "{probes:?}");
    assert!(probes.iter().all(|probe| !probe.contains("containers/storage")), "{probes:?}");
}

#[test]
fn the_podman_storage_is_the_graphroot_of_the_users_storage_conf_when_it_names_one() {
    let _turn = serial();
    let fx = Fx::new("disk-graphroot");
    let big = fx.home.join("bigdisk/graph");
    std::fs::create_dir_all(&big).unwrap();
    std::fs::create_dir_all(fx.home.join(".config/containers")).unwrap();
    std::fs::write(
        fx.home.join(".config/containers/storage.conf"),
        format!("[storage]\ndriver = \"overlay\"\ngraphroot = \"{}\"\n", big.display()),
    )
    .unwrap();
    fx.world.queue("df", vec![low(50, "/"), low(4, "/mnt/big")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(
        out.stderr.contains(&format!("on /mnt/big (the podman storage {})", big.display())),
        "{}",
        out.stderr
    );
}

#[test]
fn the_storage_conf_and_the_data_directory_follow_their_environment_variables() {
    let _turn = serial();
    let mut fx = Fx::new("disk-conf-env");
    let conf = fx.root.join("elsewhere.conf");
    let graph = fx.root.join("graph-from-conf");
    std::fs::create_dir_all(&graph).unwrap();
    std::fs::write(&conf, format!("graphroot = \"{}\"\n", graph.display())).unwrap();
    fx.set("CONTAINERS_STORAGE_CONF", &conf.to_string_lossy());
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.df_probes()[1], format!("-Pk -- {}", graph.display()));
    // No conf: the data directory the environment names, then its containers/storage.
    let mut fx = Fx::new("disk-data-env");
    let data = fx.root.join("data");
    std::fs::create_dir_all(data.join("containers/storage")).unwrap();
    fx.set("XDG_DATA_HOME", &data.to_string_lossy());
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.df_probes()[1], format!("-Pk -- {}/containers/storage", data.display()));
    // XDG_CONFIG_HOME moves the conf.
    let mut fx = Fx::new("disk-config-env");
    let config = fx.root.join("config");
    let graph = fx.root.join("graph-from-config");
    std::fs::create_dir_all(config.join("containers")).unwrap();
    std::fs::create_dir_all(&graph).unwrap();
    std::fs::write(
        config.join("containers/storage.conf"),
        format!("  graphroot=\"{}\"  \n", graph.display()),
    )
    .unwrap();
    fx.set("XDG_CONFIG_HOME", &config.to_string_lossy());
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.df_probes()[1], format!("-Pk -- {}", graph.display()));
}

#[test]
fn the_temporary_directory_is_slash_tmp_when_none_is_set() {
    let _turn = serial();
    let mut fx = Fx::new("disk-no-tmpdir");
    fx.env.remove("TMPDIR");
    // The prompt file is made by the real `mktemp`, which falls back to /tmp itself.
    let _ = fx.run(&["fx", "review"]);
    assert_eq!(fx.df_probes().last().cloned(), Some("-Pk -- /tmp".to_string()));
}

#[test]
fn a_df_that_fails_refuses_the_run_since_a_guard_that_cannot_ask_must_not_pass() {
    let _turn = serial();
    let fx = Fx::new("disk-df-fails");
    fx.world.queue("df", vec![reply(1, "")]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 1);
    assert!(
        out.stderr.contains(&format!(
            "disk floor: cannot read the free space of {} (the state directory): df failed; refusing to run",
            fx.state.display()
        )),
        "{}",
        out.stderr
    );
    assert!(!fx.backend_ran());
    assert_eq!(fx.notified("critical"), 1, "a refusal that needs a person is not a retry");
}

#[test]
fn a_df_answer_that_is_not_a_number_refuses_the_run() {
    let _turn = serial();
    for garbage in [
        "Filesystem Used\nfoo bar\n",
        "",
        "Filesystem 1024-blocks Used Available Capacity Mounted on\n",
        "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/x 1 2 -5 3% /\n",
    ] {
        let fx = Fx::new("disk-df-garbage");
        // The third read is the temporary directory.
        fx.world.queue("df", vec![low(50, "/"), low(50, "/"), reply(0, garbage)]);
        let out = fx.run(&["fx", "review"]);
        assert_eq!(out.rc, 1, "{garbage:?}: {}", out.stderr);
        assert!(
            out.stderr.contains(&format!(
                "disk floor: cannot read the free space of {} (the temporary directory): df printed nothing usable; refusing to run",
                fx.root.join("tmp").display()
            )),
            "{garbage:?}: {}",
            out.stderr
        );
        assert!(!fx.backend_ran());
    }
}

#[test]
fn a_min_free_gib_that_is_not_a_whole_number_of_at_least_one_refuses_the_run() {
    let _turn = serial();
    for bad in ["x", "0", "-5", "1.5", "010", ""] {
        let fx = Fx::new("disk-bad-floor");
        fx.profile_add(&format!("MIN_FREE_GIB={bad}"));
        let out = fx.run(&["fx", "review"]);
        assert_eq!(out.rc, 1, "{bad:?}");
        assert!(
            out.stderr.contains(&format!(
                "MIN_FREE_GIB='{bad}' is not a whole number of at least 1; set it in profile.env"
            )),
            "{bad:?}: {}",
            out.stderr
        );
        assert!(!fx.backend_ran() && fx.calls_of("df").is_empty(), "{bad:?}");
    }
}

// The floor is multiplied by 1048576 to get KiB. The bash wraps a product that does not fit to a
// negative number and then lets the run through at one KiB free, so a value above the cap refuses
// the run with 64 before any arithmetic, in both builds.
#[test]
fn a_min_free_gib_above_the_cap_refuses_the_run_with_64() {
    let _turn = serial();
    for big in ["9999999999999", "1000000", "99999999999999999999999"] {
        let fx = Fx::new("disk-big-floor");
        fx.profile_add(&format!("MIN_FREE_GIB={big}"));
        let out = fx.run(&["fx", "review"]);
        assert_eq!(out.rc, 64, "{big:?}");
        assert!(
            out.stderr.contains(&format!(
                "MIN_FREE_GIB='{big}' is above 999999, the largest floor accepted (GiB); set it in profile.env"
            )),
            "{big:?}: {}",
            out.stderr
        );
        assert!(!fx.backend_ran() && fx.calls_of("df").is_empty(), "{big:?}");
    }
}

#[test]
fn a_min_free_gib_at_the_cap_is_a_floor_and_stops_a_run_with_one_kib_free() {
    let _turn = serial();
    let fx = Fx::new("disk-cap-floor");
    fx.profile_add("MIN_FREE_GIB=999999");
    fx.world.queue("df", vec![reply(0, &df_text(1, "/mnt/state"))]);
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert!(out.stderr.contains("below MIN_FREE_GIB=999999; no run started"), "{}", out.stderr);
    assert!(!fx.backend_ran());
}

#[test]
fn the_floor_is_read_after_the_wait_for_the_slot_and_before_the_identity_check() {
    let _turn = serial();
    let fx = Fx::new("disk-order");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let keys = fx.keys();
    let at = |key: &str| keys.iter().position(|k| k == key).unwrap();
    assert!(at("flock 8") < at("df"));
    assert!(at("df") < at("gh auth switch"));
    assert_eq!(keys.iter().filter(|key| *key == "df").count(), 3);
}

// ----- the spend guard (magent#358) --------------------------------------------------------------------------------------------------

/// The guard's answer for a stop, with the alert it says is due.
fn stop_answer(level: &str, text: &str) -> String {
    format!(
        "verdict=stop\ncap_usd=25.00\ncap_basis=ceiling:3\nday_usd=210.000000\nday_max_usd=200.00\nmonth_usd=210.000000\nmonth_max_usd=2000.00\nunknown_runs=0\nmessage={GUARD_STOP}\nalert={level}\nalert_scope=day\nalert_text={text}\n"
    )
}

/// The first log of a pass that stopped before `maintainer start`: named from the clock.
fn early_log(fx: &Fx) -> String {
    std::fs::read_to_string(fx.logs().join(format!("{STAMP}-review.log"))).unwrap()
}

/// What the guard is run with: the script, the verb, the profile, the task, the state directory,
/// the clock and every cost key the profile or the defaults hold.
fn guard_check_argv(fx: &Fx) -> Vec<String> {
    let mut argv = strings(&[
        "python3",
        &fx.tree.join("scripts/cost-guard.py").to_string_lossy(),
        "check",
        "fx",
        "review",
        "--state-dir",
        &fx.state.to_string_lossy(),
        "--now",
        &EPOCH.to_string(),
    ]);
    argv.extend(strings(&[
        "COST_RUN_MAX_USD=25",
        "COST_DAY_MAX_USD=200",
        "COST_MONTH_MAX_USD=2000",
        "COST_RUN_FLOOR_USD=3",
        "COST_RUN_MIN_RUNS=5",
        "COST_RUN_P95_FACTOR=2",
        "COST_HISTORY_DAYS=30",
        "COST_SUGGEST_FACTOR=1.5",
        "COST_ALERT_PERCENT=80",
        "COST_SETTLE_HOURS=4",
    ]));
    argv
}

#[test]
fn the_guard_is_asked_once_with_the_profile_the_task_the_state_directory_the_clock_and_every_cost_key()
 {
    let _turn = serial();
    let fx = Fx::new("guard-argv");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let asked = fx.calls_of("python3 check");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].argv, guard_check_argv(&fx));
}

#[test]
fn a_key_the_profile_leaves_out_is_passed_empty_so_the_guard_refuses_rather_than_the_run_guessing()
{
    let _turn = serial();
    let fx = Fx::new("guard-empty-key");
    // A profile with no limit at all: the loader leaves the three names unset.
    let env = fx.tree.join("profiles/fx/profile.env");
    let text = std::fs::read_to_string(&env).unwrap().replace("COST_DAY_MAX_USD=200\n", "");
    std::fs::write(&env, text).unwrap();
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let argv = fx.calls_of("python3 check").remove(0).argv;
    assert!(argv.contains(&"COST_DAY_MAX_USD=".to_string()), "{argv:?}");
    assert!(!argv.iter().any(|word| word.starts_with("COST_DAY_MAX_USD=2")), "{argv:?}");
}

#[test]
fn the_cap_the_guard_names_reaches_the_plan_and_the_agent_and_nothing_before_it() {
    let _turn = serial();
    let fx = Fx::new("guard-cap");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let seen = fx.backend.seen.lock().unwrap().clone();
    // The backend is checked before anything is locked, so before the guard has answered.
    assert!(seen.contains(&"check: MAINTAINER_RUN_BUDGET_USD=<unset>".to_string()), "{seen:?}");
    assert!(seen.contains(&"plan: MAINTAINER_RUN_BUDGET_USD=25.00".to_string()), "{seen:?}");
    let agent = fx.calls_of("claude").remove(0);
    assert_eq!(agent.env.get("MAINTAINER_RUN_BUDGET_USD").map(String::as_str), Some("25.00"));
    // The helper's calls come after the export too and carry it; the guard's own call does not.
    assert!(!fx.calls_of("python3 check")[0].env.contains_key("MAINTAINER_RUN_BUDGET_USD"));
}

#[test]
fn an_inherited_cap_does_not_stand_in_for_the_guards_answer() {
    let _turn = serial();
    let mut fx = Fx::new("guard-cap-inherited");
    fx.set("MAINTAINER_RUN_BUDGET_USD", "999.00");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let agent = fx.calls_of("claude").remove(0);
    assert_eq!(agent.env.get("MAINTAINER_RUN_BUDGET_USD").map(String::as_str), Some("25.00"));
}

#[test]
fn a_stop_never_starts_the_agent_the_lease_or_gh_exits_75_and_records_the_failure_once() {
    let _turn = serial();
    let fx = Fx::new("guard-stop");
    fx.world
        .fix("python3 check", Reply { rc: 3, out: stop_answer("none", ""), err: String::new() });
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    assert_eq!(out.stdout, "");
    assert_eq!(out.stderr, format!("{GUARD_STOP}\n"));
    // Nothing after the guard ran: no lease, no GitHub, no checkout refresh, no agent, no report.
    assert_eq!(
        fx.keys(),
        [
            "date +%Y-%m-%dT%H-%M",
            "date -Is",
            "systemctl env",
            "date +%s",
            "flock 9",
            "date +%s",
            "python3 check",
            "maintainer failed",
        ]
    );
    assert!(fx.calls_of("claude").is_empty());
    let failed = fx.helper_args("failed");
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0],
        strings(&[
            "failed",
            "review",
            GUARD_STOP,
            &fx.logs().join(format!("{STAMP}-review.log")).to_string_lossy()
        ])
    );
    // The stop sentence is in the log once, the way the other failures are, and no toast went out
    // because the guard said no alert was due: a window that stays shut is not a popup per run.
    assert_eq!(early_log(&fx).matches(GUARD_STOP).count(), 1);
    assert!(fx.calls_of("notify-send").is_empty());
}

#[test]
fn the_stop_that_crosses_the_limit_raises_one_critical_popup_and_hears_the_site_hook() {
    let _turn = serial();
    let mut fx = Fx::new("guard-stop-popup");
    fx.set("MAINTAINER_ALERT_CMD", "echo hook");
    let text = "the last 24 hours cost 210.00 USD across all profiles, 105 percent of COST_DAY_MAX_USD (200.00)";
    fx.world
        .fix("python3 check", Reply { rc: 3, out: stop_answer("100", text), err: String::new() });
    fx.world.fix("sh", reply(0, "hook-output\n"));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 75);
    let toast = fx.calls_of("notify-send").remove(0);
    assert_eq!(
        toast.argv[1..6],
        strings(&["-u", "critical", "-a", "maintainer", "maintainer · fx review · SPEND LIMIT"])[..]
    );
    assert!(
        toast.argv[6].starts_with(&format!(
            "{GUARD_STOP}\nfix  wait for the window to pass, or raise the limit in profile.env (maintainer-doctor says to what)\nlog  "
        )),
        "{}",
        toast.argv[6]
    );
    let hook = fx.calls_of("sh").remove(0);
    assert_eq!(hook.argv[..3], strings(&["sh", "-c", "echo hook"])[..]);
    assert_eq!(hook.argv[3], fx.tree.join("lib/run.sh").to_string_lossy());
    assert_eq!(hook.argv[4], GUARD_STOP);
    assert_eq!(hook.env.get("MAINTAINER_ALERT_TASK").map(String::as_str), Some("fx/review"));
    assert!(hook.env.get("MAINTAINER_ALERT_LOG").is_some_and(|log| log.ends_with("-review.log")));
    assert!(early_log(&fx).contains("hook-output\n"));
}

#[test]
fn a_site_hook_that_fails_is_noted_in_the_log_and_the_stop_stays_75() {
    let _turn = serial();
    let mut fx = Fx::new("guard-stop-hook-fails");
    fx.set("MAINTAINER_ALERT_CMD", "exit 3");
    fx.world
        .fix("python3 check", Reply { rc: 3, out: stop_answer("100", "t"), err: String::new() });
    fx.world.fix("sh", reply(3, ""));
    assert_eq!(fx.run(&["fx", "review"]).rc, 75);
    assert!(
        early_log(&fx)
            .contains("run.sh: MAINTAINER_ALERT_CMD failed; the finding is in this log\n")
    );
}

#[test]
fn notification_off_silences_the_stop_popup_and_the_hook_still_runs() {
    let _turn = serial();
    let mut fx = Fx::new("guard-stop-quiet");
    fx.set("MAINTAINER_NOTIFY", "off");
    fx.set("MAINTAINER_ALERT_CMD", "echo hook");
    fx.world
        .fix("python3 check", Reply { rc: 3, out: stop_answer("100", "t"), err: String::new() });
    assert_eq!(fx.run(&["fx", "review"]).rc, 75);
    assert!(fx.calls_of("notify-send").is_empty());
    assert_eq!(fx.calls_of("sh").len(), 1);
}

#[test]
fn the_80_percent_alert_goes_out_once_at_normal_urgency_and_the_run_goes_on() {
    let _turn = serial();
    let mut fx = Fx::new("guard-80");
    fx.set("MAINTAINER_ALERT_CMD", "echo hook");
    let text = "the last 24 hours cost 170.00 USD across all profiles, 85 percent of COST_DAY_MAX_USD (200.00)";
    let answer = GUARD_OK.replace(
        "alert=none\nalert_scope=\nalert_text=\n",
        &format!("alert=80\nalert_scope=day\nalert_text={text}\n"),
    );
    fx.world.fix("python3 check", reply(0, &answer));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert_eq!(fx.calls_of("claude").len(), 1);
    // The text is in the log once, the toast says the level, and the site hook hears the text.
    assert_eq!(fx.read_log().matches(text).count(), 1);
    let toasts = fx.calls_of("notify-send");
    let alert = toasts
        .iter()
        .find(|call| call.argv[5] == "maintainer · fx review · spend at 80 percent")
        .expect("no 80 percent toast");
    assert_eq!(alert.argv[1..5], strings(&["-u", "normal", "-a", "maintainer"])[..]);
    assert!(alert.argv[6].starts_with(&format!("{text}\nlog  ")), "{}", alert.argv[6]);
    let hook = fx.calls_of("sh").remove(0);
    assert_eq!(hook.argv[4], text);
    // It is not a failure: no marker, and the run ended through its own finish.
    assert!(fx.helper_args("failed").is_empty());
    assert_eq!(fx.helper_args("finish").len(), 1);
}

#[test]
fn an_ok_answer_with_no_alert_due_sends_nothing() {
    let _turn = serial();
    let fx = Fx::new("guard-quiet");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert_eq!(fx.calls_of("python3 check").len(), 1, "the guard was never asked");
    let titles: Vec<String> =
        fx.calls_of("notify-send").iter().map(|c| c.argv[5].clone()).collect();
    assert_eq!(titles, ["maintainer · fx review"], "only the digest toast: {titles:?}");
}

/// Runs a pass whose guard answers `rc` and `out`, and checks that it refused: exit 78, a message
/// that names why, the marker, the toast, and nothing after the guard.
fn refused(tag: &str, rc: i32, out: &str, err: &str, why: &str) {
    let _turn = serial();
    let fx = Fx::new(tag);
    fx.world.fix("python3 check", Reply { rc, out: out.to_string(), err: err.to_string() });
    let run = fx.run(&["fx", "review"]);
    let log = fx.logs().join(format!("{STAMP}-review.log")).to_string_lossy().into_owned();
    let msg = format!("cost guard: {why}. No model task starts without a decision. See {log}");
    assert_eq!(run.rc, 78, "{tag}: {}", run.stderr);
    assert_eq!(run.stderr, format!("{msg}\n"), "{tag}");
    assert!(fx.calls_of("claude").is_empty(), "{tag}: the agent started");
    assert!(fx.calls_of("gh api user").is_empty(), "{tag}: GitHub was asked");
    assert!(fx.calls_of("maintainer run-lease").is_empty(), "{tag}: a lease was written");
    assert_eq!(fx.helper_args("failed").len(), 1, "{tag}");
    assert_eq!(fx.helper_args("failed")[0][2], msg, "{tag}");
    let toast = fx.calls_of("notify-send").remove(0);
    assert_eq!(toast.argv[5], "maintainer · fx review · FAILED", "{tag}");
    assert!(
        toast.argv[6].ends_with(&format!("\nfix  maintainer-doctor\nlog  {log}")),
        "{tag}: {}",
        toast.argv[6]
    );
}

#[test]
fn a_guard_that_cannot_decide_refuses_with_exit_78_and_never_starts_the_agent() {
    // A crash with nothing said, and one with a reason on its first line (its own prefix is dropped).
    refused("guard-crash", 7, "", "", "it gave no reason (exit 7)");
    refused(
        "guard-reason",
        2,
        "cost-guard: COST_DAY_MAX_USD is 'lots', which is not a positive number of US dollars\nsecond line\n",
        "",
        "COST_DAY_MAX_USD is 'lots', which is not a positive number of US dollars (exit 2)",
    );
    // What it says on standard error counts as what it said.
    refused("guard-stderr", 2, "", "cost-guard: no STATE_DIR\n", "no STATE_DIR (exit 2)");
    // python3 itself missing: the shell's 127 and its words.
    refused(
        "guard-no-python",
        127,
        "",
        "python3: command not found\n",
        "python3: command not found (exit 127)",
    );
    // An all clear needs the verdict AND the status that go with it.
    refused("guard-silent", 0, "", "", "its answer holds no verdict");
    refused("guard-ok-with-3", 3, GUARD_OK, "", "its answer holds no verdict");
    refused("guard-stop-with-0", 0, &stop_answer("none", ""), "", "its answer holds no verdict");
    refused("guard-unknown-verdict", 0, "verdict=maybe\n", "", "its answer holds no verdict");
    // A stop with no sentence is a refusal: nothing could be recorded or told.
    refused(
        "guard-stop-no-message",
        3,
        "verdict=stop\ncap_usd=25.00\n",
        "",
        "its answer stops the run and gives no reason",
    );
    // A clear with no cap leaves a run nothing to be bounded by.
    refused("guard-no-cap", 0, "verdict=ok\n", "", "its answer holds no cap");
    refused("guard-bad-cap", 0, "verdict=ok\ncap_usd=lots\n", "", "its answer holds no cap");
    refused("guard-empty-cap", 0, "verdict=ok\ncap_usd=\n", "", "its answer holds no cap");
    refused(
        "guard-cap-with-blank",
        0,
        "verdict=ok\ncap_usd=25.00 \n",
        "",
        "its answer holds no cap",
    );
    refused("guard-cap-exponent", 0, "verdict=ok\ncap_usd=1e3\n", "", "its answer holds no cap");
}

#[test]
fn a_search_path_with_no_python_refuses_before_the_clock_is_read_or_the_guard_is_asked() {
    let _turn = serial();
    let fx = Fx::new("guard-no-python-on-path");
    std::fs::remove_file(fx.home.join(".local/bin/python3")).unwrap();
    // The fixture's own search path holds no python3 either, whatever the machine running the test has.
    let mut fx = fx;
    fx.set("PATH", "/nonexistent-bin");
    let flock = fx.home.join(".local/bin/flock");
    std::fs::write(&flock, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&flock, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let run = fx.run(&["fx", "review"]);
    let log = fx.logs().join(format!("{STAMP}-review.log")).to_string_lossy().into_owned();
    assert_eq!(run.rc, 78, "{}", run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "cost guard: python3: command not found (exit 127). No model task starts without a decision. See {log}\n"
        )
    );
    assert!(fx.calls_of("python3 check").is_empty());
    assert_eq!(
        fx.calls_of("date +%s").len(),
        1,
        "only the lock deadline reads the clock; the guard's own clock is not read for a call that could not start"
    );
    assert!(fx.calls_of("claude").is_empty());
}

#[test]
fn a_tree_with_no_guard_script_refuses_before_python_is_started() {
    let _turn = serial();
    let fx = Fx::new("guard-no-script");
    std::fs::remove_file(fx.tree.join("scripts/cost-guard.py")).unwrap();
    let run = fx.run(&["fx", "review"]);
    let log = fx.logs().join(format!("{STAMP}-review.log")).to_string_lossy().into_owned();
    assert_eq!(run.rc, 78);
    assert_eq!(
        run.stderr,
        format!(
            "cost guard: {}/scripts/cost-guard.py is missing. No model task starts without a decision. See {log}\n",
            fx.tree.display()
        )
    );
    assert!(fx.calls_of("python3 check").is_empty());
    assert!(fx.calls_of("claude").is_empty());
}

#[test]
fn a_field_is_the_first_line_that_starts_with_its_name_and_a_longer_name_is_another_field() {
    let _turn = serial();
    // `verdict=` and `cap_usd=` twice: the first of each decides, as `sed -n | head -1` reads it.
    let first = Fx::new("guard-first-field");
    first.world.fix("python3 check", reply(0, &format!("{GUARD_OK}verdict=stop\ncap_usd=1.00\n")));
    assert_eq!(first.run(&["fx", "review"]).rc, 0);
    assert_eq!(first.calls_of("python3 check").len(), 1);
    let agent = first.calls_of("claude").remove(0);
    assert_eq!(agent.env.get("MAINTAINER_RUN_BUDGET_USD").map(String::as_str), Some("25.00"));
    // A name that merely ends in a field name is another field: `x_verdict=stop` is not `verdict=`.
    let suffix = Fx::new("guard-field-suffix");
    suffix.world.fix("python3 check", reply(0, &format!("x_verdict=stop\n{GUARD_OK}")));
    assert_eq!(suffix.run(&["fx", "review"]).rc, 0);
    assert_eq!(suffix.calls_of("python3 check").len(), 1);
    assert_eq!(suffix.calls_of("claude").len(), 1);
}

#[test]
fn the_guard_judges_the_run_after_the_agent_and_before_the_report_is_closed() {
    let _turn = serial();
    let fx = Fx::new("suspect");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    let asked = fx.calls_of("python3 suspect");
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].argv,
        strings(&[
            "python3",
            &fx.tree.join("scripts/cost-guard.py").to_string_lossy(),
            "suspect",
            "fx",
            "review",
            RUN_ID,
            "--state-dir",
            &fx.state.to_string_lossy(),
            "--now",
            &EPOCH.to_string(),
        ])
    );
    let keys = fx.keys();
    let at = |key: &str| keys.iter().position(|k| k == key).unwrap();
    assert!(
        at("claude") < at("python3 suspect") && at("python3 suspect") < at("maintainer finish")
    );
}

#[test]
fn what_the_suspect_check_says_goes_into_the_log_and_a_check_that_fails_stops_nothing() {
    let _turn = serial();
    let fx = Fx::new("suspect-says");
    fx.world
        .fix("python3 suspect", reply(0, "suspect: 2026-01-01T00-00-review: no usage record\n"));
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(fx.read_log().contains("suspect: 2026-01-01T00-00-review: no usage record\n"));
    // A silent answer adds no line.
    let fx = Fx::new("suspect-silent");
    assert_eq!(fx.run(&["fx", "review"]).rc, 0);
    assert!(!fx.read_log().contains("suspect:") && !fx.read_log().contains("suspect check"));
    // A check that cannot run is noted in the log; the run still closes and exits as it would have.
    let fx = Fx::new("suspect-fails");
    fx.world.fix("python3 suspect", reply(2, "cost-guard: boom\n"));
    let out = fx.run(&["fx", "review"]);
    assert_eq!(out.rc, 0, "{}", out.stderr);
    assert!(fx.read_log().contains("run.sh: the suspect check failed: cost-guard: boom\n"));
    assert_eq!(fx.helper_args("finish").len(), 1);
}

#[test]
fn a_failed_agent_is_still_judged_for_what_it_spent() {
    let _turn = serial();
    let fx = Fx::new("suspect-failed-agent");
    fx.world.set_agent(Box::new(|spec| {
        if let Sink::AppendFile(log) = &spec.stages.first().stdout {
            append(log, "something unknown broke\n");
        }
        Ok(PipelineOutcome { exits: vec![ProcExit::Code(1)] })
    }));
    fx.run(&["fx", "review"]);
    assert_eq!(fx.calls_of("python3 suspect").len(), 1);
}

#[test]
fn a_preview_never_asks_the_guard() {
    let _turn = serial();
    let fx = Fx::new("guard-preview");
    assert_eq!(fx.run(&["--show-prompt", "fx", "review"]).rc, 0);
    assert!(fx.calls_of("python3 check").is_empty() && fx.calls_of("python3 suspect").is_empty());
}
