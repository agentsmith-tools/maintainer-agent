//! What the machine allows a run (magent#361): `host_limits_check`, `catchup_wait`,
//! `take_host_slot` and `disk_floor` of `lib/run.sh`.
//!
//! On 2026-11-30 at 11:30:26 the laptop woke and seven units started in the same second. The
//! per-profile lock held the tasks of one profile apart and let the three profiles run model
//! sessions and podman verifies side by side. These steps keep that from happening again, and
//! the arithmetic they use is in [`crate::limits`].
//!
//! A limit that is not a number refuses the run. There is no silent fallback: a limit that is
//! quietly off is the failure this exists to end.
//!
//! Where the port differs from the bash on purpose:
//!
//! - `P361-fd8`: descriptor 8 already open when the slot is taken refuses the run, where the
//!   bash replaces it (see [`crate::lock`]).
//! - A limit the profile does not define at all is read as empty and refused with the message
//!   for a value that is not a number, where the bash stops with its own `unbound variable`
//!   line. `lib/defaults.env` defines all three, so a loaded profile always has them.

#[allow(
    clippy::wildcard_imports,
    reason = "the steps of one pass are split over files and share one vocabulary"
)]
use super::*;

/// The four limits as numbers, after the checks of `host_limits_check`.
#[derive(Debug, Clone, Copy)]
struct HostLimits {
    max_runs: u64,
    min_free_gib: u64,
    min_free_tmp_gib: u64,
    spread: u64,
}

impl Pass<'_, '_> {
    /// `host_limits_check`: the four limits are numbers, or the run refuses with exit 1
    /// before anything is locked.
    pub(super) fn host_limits_check(&mut self) -> Flow {
        self.limits().map(drop)
    }

    /// The limits as numbers. The refusals are those of `host_limits_check`, in its order, so
    /// a step that reads them after the check cannot meet a value the check let through.
    fn limits(&mut self) -> Flow<HostLimits> {
        let text = |pass: &Self, name: &str| pass.var(name).unwrap_or_default().to_string();
        let max_runs = text(self, "HOST_MAX_RUNS");
        let Some(max_runs_n) = limits::positive(&max_runs) else {
            self.alert(&format!(
                "HOST_MAX_RUNS='{max_runs}' is not a whole number of at least 1; set it in profile.env"
            ));
            return Err(Stop(1));
        };
        let min_free = text(self, "MIN_FREE_GIB");
        let Some(min_free_n) = limits::positive(&min_free) else {
            self.alert(&format!(
                "MIN_FREE_GIB='{min_free}' is not a whole number of at least 1; set it in profile.env"
            ));
            return Err(Stop(1));
        };
        // The floor times 1048576 must fit, so the bash refuses more than six digits.
        if min_free.len() > limits::MIN_FREE_GIB_DIGITS {
            self.alert(&format!(
                "MIN_FREE_GIB='{min_free}' is above 999999, the largest floor accepted (GiB); set it in profile.env"
            ));
            return Err(Stop(64));
        }
        let min_free_tmp = text(self, "MIN_FREE_TMP_GIB");
        let Some(min_free_tmp_n) = limits::positive(&min_free_tmp) else {
            self.alert(&format!(
                "MIN_FREE_TMP_GIB='{min_free_tmp}' is not a whole number of at least 1; set it in profile.env"
            ));
            return Err(Stop(1));
        };
        if min_free_tmp.len() > limits::MIN_FREE_GIB_DIGITS {
            self.alert(&format!(
                "MIN_FREE_TMP_GIB='{min_free_tmp}' is above 999999, the largest floor accepted (GiB); set it in profile.env"
            ));
            return Err(Stop(64));
        }
        let spread = text(self, "CATCHUP_SPREAD_SECONDS");
        let Some(spread_n) = limits::digits(&spread) else {
            self.alert(&format!(
                "CATCHUP_SPREAD_SECONDS='{spread}' is not a whole number of seconds; set it in profile.env"
            ));
            return Err(Stop(1));
        };
        Ok(HostLimits {
            max_runs: max_runs_n,
            min_free_gib: min_free_n,
            min_free_tmp_gib: min_free_tmp_n,
            spread: spread_n,
        })
    }

    /// A timer that fires after a resume fires at the moment the laptop wakes, whatever time it
    /// was set for, so every timer that came due in the night starts together. systemd hands
    /// the unit the time it was set for in `TRIGGER_TIMER_REALTIME_USEC`. A start later than
    /// that by more than the timer's own jitter is a catch-up, and waits a fixed offset inside
    /// `CATCHUP_SPREAD_SECONDS` that its profile and task name decide. A run no timer started,
    /// or one on time, does not wait.
    pub(super) fn catchup_wait(&mut self) -> Flow {
        let spread = self.limits()?.spread;
        if spread == 0 {
            return Ok(());
        }
        let Some(trigger) = self
            .exec
            .env
            .non_empty("TRIGGER_TIMER_REALTIME_USEC")
            .and_then(limits::digits)
            .map(|usec| i64::try_from(usec / 1_000_000).unwrap_or(i64::MAX))
        else {
            return Ok(());
        };
        let late = self.now().saturating_sub(trigger);
        if !limits::is_catchup(late, self.timer_jitter()) {
            return Ok(());
        }
        let offset = limits::catchup_offset(&self.profile, &self.task, spread);
        if offset == 0 {
            return Ok(());
        }
        self.append_log(&format!(
            "catch-up: the timer fired {late}s late; waiting {offset}s so the tasks of a resume do not start together\n"
        ));
        drop(self.exec.capture(&["sleep", &offset.to_string()], &[]));
        Ok(())
    }

    /// The profile lock and the host slot after it spend one `LOCK_WAIT` between them, because
    /// the two waits share the unit's start budget. A `LOCK_WAIT` that is not a number is
    /// refused by `flock` before this is read.
    pub(super) fn start_lock_clock(&mut self) {
        self.lock_deadline = 0;
        if let Some(wait) = limits::digits(&self.lock_wait) {
            let wait = i64::try_from(wait).unwrap_or(i64::MAX);
            self.lock_deadline = self.now().saturating_add(wait);
        }
    }

    /// `exec 8>"$file"` and nothing after it: the slot this run holds is replaced by the one it
    /// opens, as the shell replaces the descriptor. Returns whether the file is open on 8. A
    /// failure is printed as the shell prints one, naming the file and the reason.
    fn open_slot_file(&mut self, file: &Path) -> bool {
        // The descriptor is the slot: a slot still open would read as a taken descriptor.
        self.host_slot = None;
        match (self.svc.open_slot)(file) {
            Ok(slot) => {
                self.host_slot = Some(slot);
                true
            }
            Err(error) => {
                let line = format!("{}: {}: {error}\n", self.argv0, file.display());
                self.say_err(&line);
                false
            }
        }
    }

    /// `flock <args> 8`, whose output goes where the bash's goes. Returns whether it got the lock.
    fn flock_slot(&mut self, mode: &[&str]) -> bool {
        let mut argv = vec!["flock"];
        argv.extend_from_slice(mode);
        argv.push("8");
        let done = self.exec.capture(&argv, &[]);
        put(self.svc.out, &done.stdout);
        put(self.svc.err, &done.stderr);
        done.ok()
    }

    /// One slot file per slot, under the runtime directory so a reboot clears them and a full
    /// disk cannot stop them being opened. Descriptor 8 holds the slot, and the agent inherits
    /// it as it inherits the profile lock on 9, so a slot stays taken while anything the run
    /// started is alive.
    ///
    /// Each slot is tried without waiting, in order. When every one is busy the run queues on
    /// one, the one its name hashes to, and the kernel wakes the waiters of a file in the order
    /// they came. The wait spends what is left of `LOCK_WAIT` after the profile lock.
    pub(super) fn take_host_slot(&mut self) -> Flow {
        let max_runs = self.limits()?.max_runs;
        let base = match self.shell_value("XDG_RUNTIME_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => {
                PathBuf::from(self.exec.env.get("HOME").unwrap_or_default()).join(".local/state")
            }
        };
        let dir = base.join("maintainer-host");
        if std::fs::create_dir_all(&dir).is_err() {
            self.alert(&format!(
                "cannot create {} for the host slots; refusing to run",
                dir.display()
            ));
            return Err(Stop(1));
        }
        let slot_file = |slot: u64| dir.join(format!("host-run.{slot}.lock"));
        for slot in 1..=max_runs {
            let file = slot_file(slot);
            if !self.open_slot_file(&file) {
                self.alert(&format!(
                    "cannot open {} for the host slot; refusing to run",
                    file.display()
                ));
                return Err(Stop(1));
            }
            if self.flock_slot(&["-n"]) {
                return Ok(());
            }
        }
        let first = limits::queue_slot(&self.profile, &self.task, max_runs);
        let left = self.lock_deadline.saturating_sub(self.now());
        let wait_text = self.var("HOST_MAX_RUNS").unwrap_or_default().to_string();
        self.append_log(&format!(
            "host slots busy (HOST_MAX_RUNS={wait_text}): waiting for a host slot, up to {}s\n",
            left.max(0)
        ));
        if left > 0
            && self.open_slot_file(&slot_file(first))
            && self.flock_slot(&["-w", &left.to_string()])
        {
            return Ok(());
        }
        let wait = self.lock_wait.clone();
        self.alert_transient(&format!(
            "another run held the host slot for over {wait}s (HOST_MAX_RUNS={wait_text}), so this one never started"
        ));
        Err(Stop(75))
    }

    /// Where podman keeps images and layers: the graphroot of the user's `storage.conf` when it
    /// names one, else the rootless default. Asked of the files, not of `podman info`, which
    /// would start podman.
    fn podman_storage_dir(&self) -> PathBuf {
        let home = self.exec.env.get("HOME").unwrap_or_default().to_string();
        let conf = self.shell_value("CONTAINERS_STORAGE_CONF").map_or_else(
            || {
                let config = self
                    .shell_value("XDG_CONFIG_HOME")
                    .map_or_else(|| PathBuf::from(&home).join(".config"), PathBuf::from);
                config.join("containers/storage.conf")
            },
            PathBuf::from,
        );
        let text = std::fs::read(conf).unwrap_or_default();
        limits::graphroot(&text).unwrap_or_else(|| {
            let data = self
                .shell_value("XDG_DATA_HOME")
                .map_or_else(|| PathBuf::from(&home).join(".local/share"), PathBuf::from);
            data.join("containers/storage")
        })
    }

    /// `disk_hogs`: the four largest entries one level under `dir` as `<size> GiB <path>` joined
    /// by commas, the directory itself left out and equal sizes in name order, or `None` when
    /// `du` said nothing. `du` gets 10 seconds and its exit code is not read: it exits 1 when one
    /// subdirectory is unreadable and has still printed the rest.
    fn disk_hogs(&mut self, dir: &Path) -> Option<String> {
        let shown = dir.to_string_lossy().into_owned();
        let done =
            self.exec.capture(&["timeout", "10", "du", "-xk", "--max-depth=1", "--", &shown], &[]);
        let text = done.stdout_text();
        let mut rows: Vec<(u64, &str)> = text
            .lines()
            .map(|line| {
                let (size, path) = line.split_once('\t').unwrap_or((line, ""));
                (limits::digits(size).unwrap_or(0), path)
            })
            .filter(|(_, path)| *path != shown)
            .collect();
        rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.as_bytes().cmp(b.1.as_bytes())));
        let top: Vec<String> = rows
            .iter()
            .take(4)
            .map(|(kib, path)| format!("{} GiB {path}", limits::gib_text(*kib)))
            .collect();
        (!top.is_empty()).then(|| top.join(", "))
    }

    /// `disk_floor_one`: `df` is asked about the nearest directory that exists, since a storage
    /// nobody has used yet has no mount of its own to ask about. A `df` that fails, or whose
    /// answer is not a number, refuses the run: a guard that cannot ask must not pass. `setting`
    /// is the name of the profile setting that holds `min_free_gib`.
    fn disk_floor_one(
        &mut self,
        role: &str,
        path: &Path,
        min_free_gib: u64,
        setting: &str,
    ) -> Flow {
        let probe = limits::nearest_existing(path, &|candidate| candidate.exists());
        let done = self.exec.capture(&["df", "-Pk", "--", &probe.to_string_lossy()], &[]);
        if !done.ok() {
            self.alert(&format!(
                "disk floor: cannot read the free space of {} ({role}): df failed; refusing to run",
                path.display()
            ));
            return Err(Stop(1));
        }
        let row = limits::parse_df(&done.stdout_text());
        let Some(avail) = row.avail_kib else {
            self.alert(&format!(
                "disk floor: cannot read the free space of {} ({role}): df printed nothing usable; refusing to run",
                path.display()
            ));
            return Err(Stop(1));
        };
        if limits::meets_floor(avail, min_free_gib) {
            return Ok(());
        }
        if let Some(hogs) = self.disk_hogs(&probe) {
            self.append_log(&format!("largest under {}: {hogs}\n", probe.display()));
        }
        // A full disk heals only when somebody frees it, but the refusal costs a run nothing and
        // the next slot looks again, so it is the transient kind with the mount named.
        let floor_text = self.var(setting).unwrap_or_default().to_string();
        self.alert_transient(&format!(
            "disk floor: only {} GiB free on {} ({role} {}), below {setting}={floor_text}; no run started",
            limits::gib_text(avail),
            row.mount,
            path.display()
        ));
        Err(Stop(75))
    }

    /// The state directory and the podman storage when podman is installed each need
    /// `MIN_FREE_GIB` free before a run starts, and the temporary directory `MIN_FREE_TMP_GIB`.
    pub(super) fn disk_floor(&mut self) -> Flow {
        let limits = self.limits()?;
        let state = self.state_dir.clone();
        self.disk_floor_one("the state directory", &state, limits.min_free_gib, "MIN_FREE_GIB")?;
        if self.host().on_path("podman") {
            let storage = self.podman_storage_dir();
            self.disk_floor_one(
                "the podman storage",
                &storage,
                limits.min_free_gib,
                "MIN_FREE_GIB",
            )?;
        }
        let tmp = PathBuf::from(self.shell_value("TMPDIR").unwrap_or_else(|| "/tmp".to_string()));
        self.disk_floor_one(
            "the temporary directory",
            &tmp,
            limits.min_free_tmp_gib,
            "MIN_FREE_TMP_GIB",
        )
    }
}
