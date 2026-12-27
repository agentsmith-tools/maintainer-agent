#!/usr/bin/env python3
"""Writes release_plan_cases.json, the table both implementations of release-plan read (#339).

  python3 release_plan_cases.py > release_plan_cases.json
"""

import json

WHY = {"RELEASE_MIN_DAYS": "1", "RELEASE_MIN_DAYS_REASON": "fixture"}
THREE = {"RELEASE_MIN_DAYS": "3", "RELEASE_MIN_DAYS_REASON": "fixture"}
# Tags as [name, age in hours], oldest first. Half an hour is added by the reader, so no
# age sits on a boundary. FIVE has gaps of 240 hours: half the median is 120.
OLD = [["v0.4.0", 240]]
ONE_X = [["v1.2.0", 240]]
FIVE = [["v0.1.0", 1060], ["v0.2.0", 820], ["v0.3.0", 580], ["v0.3.1", 340], ["v0.4.0", 100]]
DAILY = [["v0.1.0", 130], ["v0.2.0", 124], ["v0.3.0", 118], ["v0.3.1", 112], ["v0.4.0", 26]]

# Gaps of 48, 48, 240 and 2000 hours: the median is 144, so the minimum is 72.
UNEVEN = [["v0.1.0", 2336], ["v0.2.0", 336], ["v0.3.0", 96], ["v0.3.1", 48], ["v0.4.0", 0]]


def aged(tags, hours):
    return [[name, age + hours] for name, age in tags]


# Eleven gaps of 1000 hours and then ten of 96: only the last ten count, so the minimum is 48.
LONG = [["v0.0.%d" % (i + 1), 960 + (11 - i) * 1000] for i in range(11)] + [["v0.1.%d" % i, (9 - i) * 96] for i in range(10)]

FIXED = "### Fixed\n\n- a crash on an empty file"
ADDED = "### Added\n\n- a new flag"
CHANGED = "### Changed\n\n- the output is sorted"
SECURITY = "### Security\n\n- a token was written to the log"
BREAKING = "### Changed\n\n- **BREAKING:** the old flag is gone"
REMOVED = "### Removed\n\n- the old flag"

CASES = []


def case(name, expect, **fields):
    entry = {"name": name, "tags": OLD, "changelog": "", "fragments": {}, "authors": {},
             "labelled": [], "profile": WHY, "args": []}
    entry.update(fields)
    entry["expect"] = expect
    CASES.append(entry)


def plan(decision, version=None, bump=None, **more):
    return dict({"exit": 0, "decision": decision, "next_version": version, "bump": bump}, **more)


def refused(words):
    return {"exit": 1, "error": words}


case("nothing unreleased", plan("none"))
case("only none fragments", plan("none"),
     fragments={"a.md": "Changed\n\nnone: an internal rename", "b.md": "Fixed\n\nnone: a test", "README.md": "page"})
case("one fixed", plan("due", "v0.4.1", "patch"), changelog=FIXED)
case("one added", plan("due", "v0.5.0", "minor"), changelog=ADDED)
case("one added fragment", plan("due", "v0.5.0", "minor"),
     fragments={"a.md": "Added\n\n- **A new flag.** ({pr}) It does a thing."})
case("one changed", plan("due", "v0.5.0", "minor"), changelog=CHANGED)
case("security beside fixed", plan("mandatory", "v0.4.1", "patch", forces=[True]),
     changelog=SECURITY + "\n\n" + FIXED, authors={"CHANGELOG.md": "boss"})
case("security beside added", plan("mandatory", "v0.5.0", "minor", forces=[True]),
     changelog=SECURITY + "\n\n" + ADDED, authors={"CHANGELOG.md": "keeper"})
case("security fragment by a maintainer", plan("mandatory", "v0.4.1", "patch", forces=[True]),
     fragments={"s.md": "Security\n\n- a token in the log"}, authors={"s.md": "boss"})
case("security by an outside contributor", plan("due", "v0.4.1", "patch", forces=[False]),
     changelog=SECURITY, authors={"CHANGELOG.md": "outsider"})
case("security by a writer who is no maintainer", plan("due", "v0.4.1", "patch", forces=[False]),
     changelog=SECURITY, authors={"CHANGELOG.md": "writer"})
case("security by a bot", plan("due", "v0.4.1", "patch", forces=[False]),
     changelog=SECURITY, authors={"CHANGELOG.md": "dependabot[bot]"})
case("security with no pull request", plan("due", "v0.4.1", "patch", forces=[False]),
     changelog=SECURITY, authors={"CHANGELOG.md": None})
case("outsider security does not beat the age cutoff", plan("none", forces=[False]),
     tags=[["v0.4.0", 2]], changelog=SECURITY, authors={"CHANGELOG.md": "outsider"}, profile=THREE)
case("labelled merge with no entry", plan("mandatory", "v0.4.1", "patch"),
     labelled=[{"number": 7, "author": "outsider", "title": "close the hole"}])
case("labelled merge ignores the age and the missing minimum", plan("mandatory", "v0.4.1", "patch"),
     tags=[["v0.4.0", 1]], profile={}, labelled=[{"number": 7, "author": "boss", "title": "close the hole"}])
case("labelled merge already released", plan("none"),
     labelled=[{"number": 6, "author": "boss", "title": "shipped in 0.4.0", "released": True}])
case("breaking before 1.0", plan("due", "v0.5.0", "minor"), changelog=BREAKING)
case("removed before 1.0", plan("due", "v0.5.0", "minor"), changelog=REMOVED)
case("fixed marked breaking before 1.0", plan("due", "v0.5.0", "minor"),
     changelog="### Fixed\n\n- **Breaking:** exit 2 is now exit 1")
case("breaking after 1.0", plan("due", "v2.0.0", "major"), tags=ONE_X, changelog=BREAKING)
case("added after 1.0", plan("due", "v1.3.0", "minor"), tags=ONE_X, changelog=ADDED)
case("changed after 1.0", plan("due", "v1.2.1", "patch"), tags=ONE_X, changelog=CHANGED)
case("two days old, minimum three", plan("none"), tags=[["v0.4.0", 48]], changelog=FIXED, profile=THREE)
case("three days old, minimum three", plan("due", "v0.4.1", "patch"), tags=[["v0.4.0", 72]], changelog=FIXED, profile=THREE)
case("derived minimum not reached", plan("none"), tags=FIVE, changelog=FIXED, profile={})
case("derived minimum reached", plan("due", "v0.4.1", "patch"),
     tags=[[n, a + 24] for n, a in FIVE], changelog=FIXED, profile={})
case("median of uneven gaps not reached", plan("none"), tags=aged(UNEVEN, 71), changelog=FIXED, profile={})
case("median of uneven gaps reached", plan("due", "v0.4.1", "patch"), tags=aged(UNEVEN, 72), changelog=FIXED, profile={})
case("only the last ten gaps count", plan("due", "v0.1.10", "patch"), tags=aged(LONG, 50), changelog=FIXED, profile={})
case("derived minimum floor of one day not reached", plan("none"),
     tags=[[n, a - 6] for n, a in DAILY], changelog=FIXED, profile={})
case("derived minimum floor of one day reached", plan("due", "v0.4.1", "patch"), tags=DAILY, changelog=FIXED, profile={})
case("fewer than five releases and no minimum", refused("fewer than five"), changelog=FIXED, profile={})
case("a minimum with no reason", refused("RELEASE_MIN_DAYS_REASON"), changelog=FIXED, profile={"RELEASE_MIN_DAYS": "1"})
case("too few entries", plan("none"), changelog=FIXED, profile=dict(WHY, RELEASE_MIN_ENTRIES="2"))
case("minimum entries of zero", refused("RELEASE_MIN_ENTRIES"), profile=dict(WHY, RELEASE_MIN_ENTRIES="0"))
case("no changelog", refused("cannot read CHANGELOG.md"), changelog=None)
case("changelog with no unreleased heading", refused("`## [Unreleased]` headings"),
     raw_changelog="# Changelog\n\n## [0.4.0]\n\n- first\n")
case("changelog with an unknown section", refused("not a section"), changelog="### Secruity\n\n- x")
case("changelog text with no section", refused("no `###` section"), changelog="- x")
case("release in progress", refused("release is in progress"),
     raw_changelog="# Changelog\n\n## [Unreleased]\n\n## [0.5.0] - 2026-01-02\n\n- x\n")
case("fragment with a bad first line", refused("first line is not"), fragments={"a.md": "security\n\n- x"})
case("fragment with no entry", refused("has no entry"), fragments={"a.md": "Security"})
case("tag list fails", refused("cannot list the tags"), changelog=FIXED, fail="for-each-ref")
case("tag list with a warning", refused("cannot list the tags"), changelog=FIXED, fail="tag-warning")
case("no release tag", refused("no release tag"), tags=[], changelog=FIXED)
case("no security label", refused("`security` label"), fail="label")
case("labelled pull requests unreadable", refused("merged `security` pull requests"), changelog=FIXED, fail="pr-list")
case("pull request of a security entry unreadable", refused("cannot read the pull request"),
     changelog=SECURITY, authors={"CHANGELOG.md": "boss"}, fail="pulls")
case("permission unreadable", refused("cannot read the permission"),
     changelog=SECURITY, authors={"CHANGELOG.md": "boss"}, fail="permission")
case("model lowers changed to patch", plan("due", "v0.4.1", "patch"), changelog=CHANGED,
     args=["--bump", "patch", "--reason", "internal only"])
case("model raises fixed to minor", plan("due", "v0.5.0", "minor"), changelog=FIXED,
     args=["--bump", "minor", "--reason", "the diff removes a flag"])
case("model may not go below breaking", refused("needs at least a minor"), changelog=BREAKING,
     args=["--bump", "patch", "--reason", "small"])
case("model major before 1.0 is held", refused("held for a maintainer"), changelog=FIXED,
     args=["--bump", "major", "--reason", "big"])
case("profile rule", plan("due", "v0.4.1", "patch"), changelog=ADDED, profile=dict(WHY, RELEASE_BUMP_RULE="added=patch"))
case("profile rule major before 1.0 is held", refused("held for a maintainer"), changelog=ADDED,
     profile=dict(WHY, RELEASE_BUMP_RULE="added=major"))
case("profile rule unreadable", refused("RELEASE_BUMP_RULE"), profile=dict(WHY, RELEASE_BUMP_RULE="added=big"))
case("a higher tag off main", plan("due", "v0.6.1", "patch"), changelog=FIXED, side_tag="v0.6.0")

print(json.dumps(CASES, indent=1))
