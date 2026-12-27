//! `maintainer-repo prune [--dry-run]`: delete the branches that are merged into
//! `origin/main`, on the remote and locally.
//!
//! The order of calls is the bash's: `git fetch -q --prune origin`, one
//! `gh pr list`, `git for-each-ref` on the remote refs, a `git merge-base
//! --is-ancestor` and a `git push -q origin --delete` per branch, the same for
//! the local branches with `git branch -D`, and on a real run `git worktree
//! prune` and `git remote prune origin`.
//!
//! # The open-pull-request guard
//!
//! A remote branch that is the head of an open pull request is kept, merged or
//! not ([`decide_remote`]). `gh pr list` is asked for `GH_LIST_LIMIT` rows. A
//! listing that fails, or that fills the limit and so may be cut off, ends the
//! run before any branch is deleted, on a dry run too.
//!
//! # Kept as the bash has it
//!
//! - **Dry runs exit 1.** The last command of the bash function is
//!   `[ "$dry" = 0 ] && { ... }`, so a dry run (or `POST=off`) ends with that
//!   test's status.
//! - Only a *first* argument equal to `--dry-run` is a dry run. `--dryrun` and
//!   `--verbose --dry-run` delete for real.
//! - A merged local branch that is checked out cannot be deleted. `git branch
//!   -D` fails, nothing is printed, and the section does not say `none`.
//! - `git branch -D`, not `-d`: a branch merged into `origin/main` is deleted
//!   even when the local `main` has not caught up.
//!
//! # Found, not fixed
//!
//! The guard looks at the head of each open pull request and not at its base. A
//! merged branch that another open pull request targets is still deleted. There
//! is no confirmation, and `POST=off` is the only brake.

use crate::ctx::{Call, Ctx, R, Stop};
use crate::shellish::{cmd_subst, decimal_integer, lines, read_trim};
use crate::{Settings, enter_repo};
use mx_core::Fact;
use std::ffi::OsString;

/// What the first argument asks for. Only the exact word `--dry-run` counts.
#[must_use]
pub fn is_dry_run(args: &[OsString]) -> bool {
    args.first().is_some_and(|arg| arg == "--dry-run")
}

/// The head names `gh pr list` printed, one per line, as `mapfile -t` reads the
/// bash's `$(...)`: an empty listing is no name at all.
#[must_use]
pub fn open_heads(gh_output: &[u8]) -> Vec<String> {
    lines(&cmd_subst(gh_output))
        .iter()
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .collect()
}

/// What one remote branch asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Not a candidate: a protected name, not merged, or merge state unknown.
    Skip,
    /// Has an open pull request, so it stays and `keep` is printed.
    KeepOpenPr,
    /// Merged into `origin/main`: delete it, or list it on a dry run.
    Delete,
}

/// The names `prune` never touches. `HEAD` appears only among remote refs
/// (`origin/HEAD`).
#[must_use]
pub fn is_protected(name: &str, remote: bool) -> bool {
    matches!(name, "main" | "master") || (remote && name == "HEAD")
}

/// Decides one remote branch.
///
/// A branch named in `open_heads` is kept. `merged` is asked only when the name
/// passes the two tests that come first, as the bash runs `git merge-base` only
/// then. Its answer is a fact: `Known(true)` for status 0, `Known(false)` for 1,
/// and `Unreadable` for any other status. Only a known `true` deletes.
pub fn decide_remote(
    branch: &str,
    open_heads: &[String],
    merged: impl FnOnce() -> Fact<bool>,
) -> Verdict {
    if is_protected(branch, true) {
        return Verdict::Skip;
    }
    if open_heads.iter().any(|head| head == branch) {
        return Verdict::KeepOpenPr;
    }
    delete_if_merged(&merged())
}

/// Decides one local branch. There is no open-pull-request test for local ones.
pub fn decide_local(branch: &str, merged: impl FnOnce() -> Fact<bool>) -> Verdict {
    if is_protected(branch, false) {
        return Verdict::Skip;
    }
    delete_if_merged(&merged())
}

fn delete_if_merged(merged: &Fact<bool>) -> Verdict {
    match merged {
        Fact::Known(true) => Verdict::Delete,
        Fact::Known(false) | Fact::Absent | Fact::Unreadable(_) => Verdict::Skip,
    }
}

/// `git merge-base --is-ancestor REV origin/main`, as a fact. Its standard
/// output goes through, and its standard error is dropped.
fn is_ancestor(ctx: &mut Ctx<'_>, rev: &str) -> Fact<bool> {
    let done = ctx.git(&["merge-base", "--is-ancestor", rev, "origin/main"]);
    ctx.show_out(&done);
    match done.rc {
        0 => Fact::Known(true),
        1 => Fact::Known(false),
        rc => Fact::Unreadable(format!("git merge-base exited {rc}")),
    }
}

/// The branch names a `for-each-ref` printed, as the bash's `while read -r`
/// reads them. A name that is not UTF-8 ends the program before anything is
/// deleted (decision P1H-8).
fn names(ctx: &mut Ctx<'_>, stdout: &[u8]) -> R<Vec<String>> {
    let mut found = Vec::new();
    for line in lines(stdout) {
        let name = read_trim(line);
        if name.is_empty() {
            continue;
        }
        match std::str::from_utf8(name) {
            Ok(text) => found.push(text.to_string()),
            Err(_) => {
                return Err(ctx.die(&format!(
                    "a branch name is not UTF-8 text, so nothing was deleted: {}",
                    String::from_utf8_lossy(name)
                )));
            }
        }
    }
    Ok(found)
}

/// The heads of the open pull requests, or the end of the run when the listing
/// cannot be trusted. `gh`'s own error goes through to standard error.
fn list_open_heads(ctx: &mut Ctx<'_>, settings: &Settings) -> R<Vec<String>> {
    let Some(limit) = settings.tunable(&ctx.vars, "GH_LIST_LIMIT") else {
        // `$GH_LIST_LIMIT` under `set -u`.
        let script = ctx.script_name();
        ctx.put_err(format!("{script}: line 37: GH_LIST_LIMIT: unbound variable\n").as_bytes());
        return Err(Stop(1));
    };
    let listing = ctx.exec(
        &Call::new([
            "gh",
            "pr",
            "list",
            "--repo",
            settings.slug.as_str(),
            "--state",
            "open",
            "--limit",
            limit.as_str(),
            "--json",
            "headRefName",
            "--jq",
            ".[].headRefName",
        ])
        .at(37),
    );
    ctx.show_err(&listing);
    if !listing.ok() {
        return Err(ctx.die("could not list the open pull requests, so nothing was deleted"));
    }
    let heads = open_heads(&listing.stdout);
    let room = decimal_integer(&limit);
    if room.is_none() {
        // `[ N -lt B ]` with a `B` that is no integer says so and is false.
        let script = ctx.script_name();
        ctx.put_err(
            format!("{script}: line 39: [: {limit}: integer expression expected\n").as_bytes(),
        );
    }
    if !room.is_some_and(|room| i64::try_from(heads.len()).is_ok_and(|count| count < room)) {
        return Err(ctx.die(&format!(
            "gh listed {limit} open pull requests, so the list may be cut off and nothing was deleted. Raise MAINTAINER_GH_LIST_LIMIT."
        )));
    }
    Ok(heads)
}

/// `maintainer-repo prune`.
pub fn cmd_prune(ctx: &mut Ctx<'_>, settings: &Settings, args: &[OsString]) -> R<i32> {
    let mut dry = is_dry_run(args);
    if settings.rehearsal() {
        dry = true;
        ctx.say("POST=off: listing only, nothing will be deleted");
    }
    enter_repo(ctx, settings, 32)?;
    let fetch = ctx.git(&["fetch", "-q", "--prune", "origin"]);
    ctx.show_both(&fetch);
    if !fetch.ok() {
        return Err(ctx.die("fetch failed"));
    }

    let open_heads = list_open_heads(ctx, settings)?;

    ctx.say("remote branches merged into main:");
    let refs = ctx.git(&["for-each-ref", "--format=%(refname:strip=3)", "refs/remotes/origin"]);
    ctx.show_err(&refs);
    let remote = names(ctx, &refs.stdout)?;
    let mut deletable = 0_u32;
    for branch in &remote {
        match decide_remote(branch, &open_heads, || is_ancestor(ctx, &format!("origin/{branch}"))) {
            Verdict::Skip => {}
            Verdict::KeepOpenPr => ctx.say(&format!("  keep   {branch} (open PR)")),
            Verdict::Delete => {
                deletable += 1;
                if dry {
                    ctx.say(&format!("  would delete {branch}"));
                } else {
                    let push = ctx.git(&["push", "-q", "origin", "--delete", branch]);
                    ctx.show_out(&push);
                    if push.ok() {
                        ctx.say(&format!("  deleted {branch}"));
                    } else {
                        ctx.say(&format!(
                            "  could not delete {branch} (protected or already gone)"
                        ));
                    }
                }
            }
        }
    }
    if deletable == 0 {
        ctx.say("  none");
    }

    ctx.say("local branches fully merged into main:");
    let heads = ctx.git(&["for-each-ref", "--format=%(refname:strip=2)", "refs/heads"]);
    ctx.show_err(&heads);
    let local = names(ctx, &heads.stdout)?;
    let mut mergeable = 0_u32;
    for branch in &local {
        if decide_local(branch, || is_ancestor(ctx, branch)) == Verdict::Delete {
            mergeable += 1;
            if dry {
                ctx.say(&format!("  would delete {branch}"));
            } else if ctx.git(&["branch", "-D", branch]).ok() {
                ctx.say(&format!("  deleted {branch}"));
            }
        }
    }
    if mergeable == 0 {
        ctx.say("  none");
    }
    if dry {
        // `[ "$dry" = 0 ] && { ...; }` is the last command: false, status 1.
        return Ok(1);
    }
    let worktrees = ctx.git(&["worktree", "prune"]);
    ctx.show_both(&worktrees);
    drop(ctx.git(&["remote", "prune", "origin"]));
    ctx.say("worktrees and remote refs pruned");
    Ok(0)
}
