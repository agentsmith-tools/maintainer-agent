# When a release is owed

```sh
maintainer-repo release-check
```

It reads, and never tags or publishes. A published crates.io or npm version
cannot be replaced, so cutting one stays a human decision.

## What it reads

It fetches tags, takes the last tag reachable from `origin/main`, and lists the
commits since. Then it counts:

| line | source |
|---|---|
| production files touched | `git diff` of the tag against `origin/main`, limited to the profile's `PROD_GLOBS` |
| shipped surface touched | the same, limited to `SHIPPED_GLOBS`: what a release publishes. `PROD_GLOBS` includes CI, because a workflow change must invalidate a receipt; a release does not carry CI |
| Security and Added sections | the `## [Unreleased]` section of `CHANGELOG.md`, and the fragments in `changelog.d/` when that directory exists |
| removed-capability wording | `no longer`, `used to succeed`, `used to work` and `refuses` in that section and in those fragments |
| fragments read | how many `changelog.d/` files it read; the line exists only when the directory does |

A profile that declares no `PROD_GLOBS` or `SHIPPED_GLOBS` gets a warning, since
unset is not the same as untouched.

## Changelog fragments

A repository can keep its release notes in `changelog.d/`, one file per pull request
(lacs-project/sysknife#878). The release bump folds them into `CHANGELOG.md`, so between a
merge and the bump `## [Unreleased]` is empty and the three lines that choose the digit
would read nothing for a release that holds a security fix. When `changelog.d/` exists,
`release-check` reads it too, from the same working tree and with the same notes about an
uncommitted file or a checkout behind `origin/main`:

- The files are every `*.md` in the directory except exactly `README.md`, dot files
  included, in byte order.
- The first line names the section: exactly `Added`, `Changed`, `Fixed` or `Security`,
  with trailing white space dropped. The check appends the fragment to the Unreleased
  text as an `### <first line>` block followed by the body, so the section counts, the
  wording count and the empty-section test all see it.
- A body that starts with `none:` adds nothing.
- Any other first line is named in the output and not counted. Neither is its wording.
- The line `changelog.d fragments read: N` says how many files it read. It exists only when
  the directory does, so an empty directory and one that was never read look different.
  A repository without `changelog.d/` gets the report it always got.
- A fragment or a directory it cannot read is named, and the report warns that the
  verdict rests on partial input. It is never skipped.

A name or a first line is text a contributor wrote, so the report shows every byte
outside letters, digits, space and `._/+@=,:#()-` as `?`, and cuts a first line to 40 bytes.

The format and the fold belong to sysknife's `scripts/release_versions.py`. This check
mirrors the file selection, the first line and the `none:` body, and leaves out the rest:
a fragment with no body or a `none:` with no reason (the bump refuses both, this counts a
bare section name as a bare heading in `CHANGELOG.md` counts), the `{pr}` placeholder and
the pull request number it needs, the ban on a heading inside the entry, and Unicode
white space (only the shell's `[:space:]` is trimmed). The bump stops on what it cannot
fold, so a malformed fragment is not a way to ship a wrong digit, only a reason the
release stops later.

## The verdict and the digit

- no production file changed: docs and tests only, a release is optional;
- a Security section or removed-capability wording: **release due**;
- otherwise production code changed and a release is worthwhile.

The digit follows the CHANGELOG's own rule. While the major version is 0, a
change that makes something that used to succeed now refuse is a break, and a
break moves the middle digit. Everything else, compatible additions and fixes,
moves the last. A security fix moves the middle digit as well, because it has
to reach every pinned installation.

## When its answer may be wrong

It says so instead of guessing. It reads the CHANGELOG from the working tree
while the counts come from `origin/main`, so it prints which branch it read,
warns when `CHANGELOG.md` has uncommitted changes, and warns when `HEAD` is
behind `origin/main`: that checkout lacks entries the file about to be tagged
has, and a break read as a patch would reach everyone pinned to the series.
An empty Unreleased section is reported too, with the newest version heading,
because it usually means the section was already promoted. With `changelog.d/` in the
tree the section is empty only when the counted fragments add nothing either.
