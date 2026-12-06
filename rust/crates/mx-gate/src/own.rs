//! Who counts as approved (issue 331): how `merge` and `update` meet the approval requirement of a
//! pull request. bash `approval_route`, `base_requirement`, `own_ready` and `required_at_head`; the
//! engine's `approval_route` calls the readers of this module in the bash order.
//!
//! - [`Route::Review`]: somebody else opened it, the latest verdict of the gate account approves the
//!   head, and `reviewDecision` is `APPROVED`, or empty when the base requires no approving review.
//! - [`Route::NoneRequired`] (path A): the gate account opened it, and the base branch requires 0
//!   approving reviews by its branch protection and by its rules.
//! - [`Route::AdminBypass`] (path B): the gate account opened it, the base requires more, the base
//!   has no rule `--admin` would skip besides the review count ([`Skip`]), the account is an admin,
//!   and every source that requires reviews exempts it. `merge` then compares every required check
//!   with what reported at the head ([`judge`]) and merges with `--admin`.
//!
//! Paths A and B also need: not a draft, the label [`OWN_PR_LABEL`], and no review at the head that
//! asks for changes. A fact that cannot be read refuses with exit 1, a fact that says no with exit 3.

#![allow(
    clippy::doc_markdown,
    reason = "each variant quotes the bash die line it replaces, with its $variables"
)]

use crate::{Action, GhFailure, PrNumber, Review};
use serde_json::{Map, Value};
use thiserror::Error;

/// The label that says a pull request of the gate account's own is finished: bash `OWN_PR_LABEL`.
/// The gate never creates it; a repository that has none takes neither path.
pub const OWN_PR_LABEL: &str = "ready-to-merge";

/// What `gh api repos/R/branches/B/protection` ends with when the branch has no classic
/// protection: the one failure of that read that is an answer.
pub const NOT_PROTECTED: &str = "gh: Branch not protected (HTTP 404)";

/// The id GitHub gives the admin role as a bypass actor of a ruleset (`actor_type` `RepositoryRole`).
pub const ADMIN_ROLE: i64 = 5;

/// The rule types path B merges past with `--admin`: the review count it stands in for, the
/// required checks it compares with the head itself, and four that a squash merge of an existing
/// branch keeps anyway. Any other type, a merge queue or code scanning among them, is a [`Skip`].
pub const SAFE_RULE_TYPES: [&str; 6] = [
    "creation",
    "deletion",
    "non_fast_forward",
    "required_linear_history",
    "pull_request",
    "required_status_checks",
];

/// Every setting inside `required_pull_request_reviews` of a classic protection the gate knows. Any
/// other one may be a rule `--admin` skips, so path B treats it as one.
pub const KNOWN_CLASSIC_REVIEWS: [&str; 6] = [
    "url",
    "required_approving_review_count",
    "dismiss_stale_reviews",
    "dismissal_restrictions",
    "require_code_owner_reviews",
    "require_last_push_approval",
];

/// Every setting of a classic branch protection the gate knows. Any other one may be a rule
/// `--admin` skips, so path B treats it as one.
pub const KNOWN_CLASSIC: [&str; 13] = [
    "url",
    "required_status_checks",
    "enforce_admins",
    "required_pull_request_reviews",
    "required_conversation_resolution",
    "lock_branch",
    "required_signatures",
    "restrictions",
    "required_linear_history",
    "allow_force_pushes",
    "allow_deletions",
    "block_creations",
    "allow_fork_syncing",
];

/// A check the base branch requires: its name, and the id of the app that must report it, when a
/// source names one. A check bound to an app counts only from that app, and only a check bound to
/// none may be met by a commit status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredCheck {
    pub name: String,
    pub app: Option<i128>,
}

/// A rule `--admin` would skip besides the review count, and where it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skip {
    /// The setting or rule type, every control character written as `\xNN`.
    pub name: String,
    /// `branch protection` or `rules`.
    pub found_in: &'static str,
}

/// How the approval requirement of a pull request is met (bash `ROUTE`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Somebody else's pull request, approved at the head by the gate account.
    Review,
    /// Path A: `base` requires no approving review.
    NoneRequired { base: String },
    /// Path B: `base` requires `required` approving reviews, the gate account is an admin every
    /// source of the requirement exempts, and `checks` are what the base requires to pass.
    AdminBypass { base: String, required: u64, checks: Vec<RequiredCheck> },
}

impl Route {
    /// Path A or B: the pull request is the gate account's own.
    #[must_use]
    pub fn is_own(&self) -> bool {
        !matches!(self, Self::Review)
    }

    /// Path B: the merge carries `--admin`.
    #[must_use]
    pub fn bypass(&self) -> Bypass {
        if matches!(self, Self::AdminBypass { .. }) { Bypass::Admin } else { Bypass::NotUsed }
    }
}

/// Whether `gh pr merge` carries `--admin`. Only [`Route::AdminBypass`] makes [`Bypass::Admin`], and
/// the merger reads it off the approval witness, so no caller can choose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bypass {
    NotUsed,
    Admin,
}

/// What `own_ready` reads from `gh pr view N --json isDraft,labels`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    Draft,
    Unlabelled,
}

/// python3's `isinstance(v, int) and not isinstance(v, bool) and 0 <= v < below`. A JSON number with
/// a fraction or an exponent is a float there and is not whole here either. Every `i64` is below
/// 2**63, so `below` = `None` is that bound.
fn whole(v: &Value, below: Option<i64>) -> Option<i64> {
    v.as_i64().filter(|n| *n >= 0 && below.is_none_or(|b| *n < b))
}

const BELOW_2_31: Option<i64> = Some(1 << 31);

/// python3's `v is None or isinstance(v, int) and not isinstance(v, bool)`, for an app id: `Some(None)`
/// for null, `Some(Some(n))` for a whole number of either sign, `None` for anything else. A number past
/// the range of `u64` reads as a float here and is refused, where python3 would take it.
#[allow(
    clippy::option_option,
    reason = "absent or null, a number, and anything else are three answers, as in the bash"
)]
fn app_id(v: Option<&Value>) -> Option<Option<i128>> {
    match v {
        None | Some(Value::Null) => Some(None),
        Some(n) => n.as_i64().map(i128::from).or_else(|| n.as_u64().map(i128::from)).map(Some),
    }
}

/// python3's `d.get(key)` in the bash: absent and null are both `None`.
fn got<'v>(d: &'v Map<String, Value>, key: &str) -> Option<&'v Value> {
    d.get(key).filter(|v| !v.is_null())
}

/// The bash's `arr`: absent or null is an empty list, a list is itself, anything else is `None`.
fn list(v: Option<&Value>) -> Option<&[Value]> {
    match v {
        None | Some(Value::Null) => Some(&[]),
        Some(Value::Array(items)) => Some(items),
        Some(_) => None,
    }
}

/// The bash's `clean`: every C0 control character, DEL and every C1 control character written as
/// `\xNN`, so a name from GitHub cannot move the cursor or end a line of what the gate prints.
#[must_use]
pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| {
            let n = u32::from(c);
            if n < 32 || n == 127 || (128..160).contains(&n) {
                format!("\\x{n:02x}")
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// A character python3's `str.strip()` removes: Unicode white space, and the four separators
/// `\x1c` to `\x1f` that python also counts.
fn python_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// The lines of a `--jq` answer as the bash's python3 reads them: `str.splitlines()`, which also
/// breaks at `\r`, `\x0b`, `\x0c`, `\x1c` to `\x1e`, `\u{85}`, `\u{2028}` and `\u{2029}`, with the
/// lines `if not ln.strip()` skips left out. A JSON value split by one of them does not parse, in
/// either gate.
pub(crate) fn python_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !matches!(
            c,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            continue;
        }
        lines.push(&text[start..at]);
        start = at + c.len_utf8();
        if c == '\r' && chars.peek().map(|&(_, n)| n) == Some('\n') {
            chars.next();
            start += 1;
        }
    }
    lines.push(&text[start..]);
    lines.retain(|line| !line.chars().all(python_space));
    lines
}

impl Readiness {
    /// `None` is an answer that is not one: not an object, `isDraft` not a boolean, `labels` not a
    /// list of objects whose `name` is a text.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let d: Value = serde_json::from_str(text).ok()?;
        let draft = d.get("isDraft")?.as_bool()?;
        let labels = d.get("labels")?.as_array()?;
        let names: Vec<&str> =
            labels.iter().map(|l| l.get("name").and_then(Value::as_str)).collect::<Option<_>>()?;
        Some(if draft {
            Self::Draft
        } else if names.contains(&OWN_PR_LABEL) {
            Self::Ready
        } else {
            Self::Unlabelled
        })
    }
}

/// Where the branch of a pull request lives (`gh pr view N --json headRefName,isCrossRepository`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadBranch {
    /// A branch of this repository, by name.
    Here(String),
    /// A branch of a fork, whose pushes this repository's activity does not list.
    Elsewhere,
}

impl HeadBranch {
    /// `None` when the answer is not an object with a non-empty text `headRefName` free of tabs and
    /// newlines and a boolean `isCrossRepository`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let d: Value = serde_json::from_str(text).ok()?;
        let name = d.get("headRefName")?.as_str()?;
        let cross = d.get("isCrossRepository")?.as_bool()?;
        if name.is_empty() || name.contains(['\t', '\n']) {
            return None;
        }
        Some(if cross { Self::Elsewhere } else { Self::Here(name.to_string()) })
    }
}

/// Who pushed to the branch of a pull request of the gate account's own, from GitHub's activity of
/// the branch (`gh api --paginate 'repos/R/activity?ref=refs/heads/B&direction=desc&per_page=100'
/// --jq '.[] | {type: .activity_type, actor: .actor.login, after}'`), newest first. The author and
/// committer of a commit are text anyone can write; the actor of a push is the account GitHub
/// authenticated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pushers {
    /// The gate account made every push, branch creation and update of the branch.
    Own,
    /// The newest activity another account made, or one GitHub links to no account: the actor,
    /// the kind of activity and the first eight characters of the commit it left, each through
    /// [`clean`].
    Foreign { actor: String, kind: String, after_8: String },
}

/// The words for an actor GitHub links to no account.
const NOBODY: &str = "nobody GitHub knows";

impl Pushers {
    /// `None` when a line is not an object with a text `type` and `after` and a text or null
    /// `actor`, when nothing is listed, or when the newest activity left a commit other than `head`
    /// (a deletion leaves none).
    #[must_use]
    pub fn parse(text: &str, me: &str, head: &str) -> Option<Self> {
        let mut rows = Vec::new();
        for line in python_lines(text) {
            let r: Value = serde_json::from_str(line).ok()?;
            let r = r.as_object()?;
            let kind = r.get("type")?.as_str()?.to_string();
            let actor = match r.get("actor") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return None,
            };
            let after = r.get("after")?.as_str()?.to_string();
            rows.push((kind, actor, after));
        }
        let (_, _, after) = rows.first()?;
        if after != head {
            return None;
        }
        let me = me.to_lowercase();
        for (kind, actor, after) in rows {
            if actor.as_deref().unwrap_or("").to_lowercase() != me {
                return Some(Self::Foreign {
                    actor: clean(actor.as_deref().unwrap_or(NOBODY)),
                    kind: clean(&kind),
                    after_8: clean(&after.chars().take(8).collect::<String>()),
                });
            }
        }
        Some(Self::Own)
    }
}

/// How many reviews at `head` ask for changes.
#[must_use]
pub fn changes_requested_at(reviews: &[Review], head: &str) -> usize {
    reviews
        .iter()
        .filter(|r| r.state == "CHANGES_REQUESTED" && r.commit_id.as_deref() == Some(head))
        .count()
}

/// What the classic protection of the base branch says (`gh api repos/R/branches/B/protection`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classic {
    /// `required_pull_request_reviews.required_approving_review_count`, 0 with no such object.
    pub count: u64,
    /// `enforce_admins.enabled`, `None` when the answer does not say.
    pub enforce: Option<bool>,
    /// The first setting `--admin` would skip: `required_conversation_resolution`,
    /// `require_code_owner_reviews`, `required_pull_request_reviews.require_last_push_approval`,
    /// `lock_branch`, `required_status_checks.strict` (the branch must
    /// be up to date), `required_signatures` or `restrictions` when on, in that order, then any
    /// setting the gate does not know ([`KNOWN_CLASSIC`], and [`KNOWN_CLASSIC_REVIEWS`] inside
    /// `required_pull_request_reviews`), by name.
    pub skip: Option<String>,
    /// `required_status_checks`: every `checks` entry, then every `contexts` name no entry has.
    pub checks: Vec<RequiredCheck>,
}

impl Classic {
    /// A branch with no classic protection.
    #[must_use]
    pub fn unprotected() -> Self {
        Self { count: 0, enforce: None, skip: None, checks: Vec::new() }
    }

    /// The answer of the read, or `Err` with what to quote. "Branch not protected" is
    /// [`Classic::unprotected`]; any other failure, and an answer that does not parse, is not an
    /// answer.
    pub fn read(answer: Result<String, GhFailure>) -> Result<Self, String> {
        match answer {
            Ok(text) => Self::parse(&text).ok_or(text),
            Err(failure) if failure.output.ends_with(NOT_PROTECTED) => Ok(Self::unprotected()),
            Err(failure) => Err(failure.output),
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let p: Value = serde_json::from_str(text).ok()?;
        let p = p.as_object()?;
        let mut unknown: Vec<String> =
            p.keys().filter(|k| !KNOWN_CLASSIC.contains(&k.as_str())).map(|k| clean(k)).collect();
        let (count, owners, last_push) = match got(p, "required_pull_request_reviews") {
            None => (0, false, false),
            Some(reviews) => {
                let reviews = reviews.as_object()?;
                let n = whole(reviews.get("required_approving_review_count")?, BELOW_2_31)?;
                let flag = |key: &str| match reviews.get(key) {
                    None => Some(false),
                    Some(v) => v.as_bool(),
                };
                let owners = flag("require_code_owner_reviews")?;
                let last_push = flag("require_last_push_approval")?;
                unknown.extend(
                    reviews
                        .keys()
                        .filter(|k| !KNOWN_CLASSIC_REVIEWS.contains(&k.as_str()))
                        .map(|k| clean(&format!("required_pull_request_reviews.{k}"))),
                );
                (u64::try_from(n).ok()?, owners, last_push)
            }
        };
        let enforce = p
            .get("enforce_admins")
            .and_then(Value::as_object)
            .and_then(|ea| ea.get("enabled"))
            .and_then(Value::as_bool);
        let conv = match got(p, "required_conversation_resolution") {
            None => false,
            Some(c) => c.as_object()?.get("enabled")?.as_bool()?,
        };
        let lock = match got(p, "lock_branch") {
            None => false,
            Some(c) => c.as_object()?.get("enabled")?.as_bool()?,
        };
        let signatures = match got(p, "required_signatures") {
            None => false,
            Some(c) => c.as_object()?.get("enabled")?.as_bool()?,
        };
        let mut checks: Vec<RequiredCheck> = Vec::new();
        let mut strict = false;
        if let Some(rsc) = got(p, "required_status_checks") {
            let rsc = rsc.as_object()?;
            strict = match rsc.get("strict") {
                None => false,
                Some(v) => v.as_bool()?,
            };
            for c in list(rsc.get("checks"))? {
                let c = c.as_object()?;
                let name = c.get("context")?.as_str()?.to_string();
                let app = app_id(c.get("app_id"))?;
                checks.push(RequiredCheck { name, app });
            }
            for name in list(rsc.get("contexts"))? {
                let name = name.as_str()?;
                if !checks.iter().any(|c| c.name == name) {
                    checks.push(RequiredCheck { name: name.to_string(), app: None });
                }
            }
        }
        unknown.sort();
        let skip = [
            ("required_conversation_resolution", conv),
            ("require_code_owner_reviews", owners),
            ("required_pull_request_reviews.require_last_push_approval", last_push),
            ("lock_branch", lock),
            ("required_status_checks.strict", strict),
            ("required_signatures", signatures),
            ("restrictions", got(p, "restrictions").is_some()),
        ]
        .into_iter()
        .find_map(|(name, on)| on.then(|| name.to_string()))
        .or_else(|| unknown.into_iter().next());
        Some(Self { count, enforce, skip, checks })
    }
}

/// Every parameter of a `pull_request` rule the gate knows. Any other one may be a rule `--admin`
/// skips, so path B treats it as one.
pub const KNOWN_REVIEW_PARAMS: [&str; 10] = [
    "required_approving_review_count",
    "dismiss_stale_reviews_on_push",
    "dismissal_restriction",
    "automatic_copilot_code_review_enabled",
    "required_review_thread_resolution",
    "require_code_owner_review",
    "require_last_push_approval",
    "require_extra_approval_for_unattributed_changes",
    "required_reviewers",
    "allowed_merge_methods",
];

/// The parameters of a `pull_request` rule that `--admin` would skip, in the bash order: the four
/// flags that are on, a non-empty `required_reviewers`, `allowed_merge_methods` without `squash`,
/// then every parameter outside [`KNOWN_REVIEW_PARAMS`] by name. `None` when a flag is not a
/// boolean, `required_reviewers` not a list, or `allowed_merge_methods` not a list of texts.
fn review_rule_skips(params: &Map<String, Value>) -> Option<Vec<String>> {
    let mut skips = Vec::new();
    for key in [
        "required_review_thread_resolution",
        "require_code_owner_review",
        "require_last_push_approval",
        "require_extra_approval_for_unattributed_changes",
    ] {
        match params.get(key) {
            None | Some(Value::Bool(false)) => {}
            Some(Value::Bool(true)) => skips.push(key.to_string()),
            Some(_) => return None,
        }
    }
    match params.get("required_reviewers") {
        None => {}
        Some(Value::Array(reviewers)) => {
            if !reviewers.is_empty() {
                skips.push("required_reviewers".to_string());
            }
        }
        Some(_) => return None,
    }
    match params.get("allowed_merge_methods") {
        None => {}
        Some(Value::Array(methods)) => {
            let methods: Vec<&str> = methods.iter().map(Value::as_str).collect::<Option<_>>()?;
            if !methods.contains(&"squash") {
                skips.push("allowed_merge_methods".to_string());
            }
        }
        Some(_) => return None,
    }
    let mut unknown: Vec<String> = params
        .keys()
        .filter(|k| !KNOWN_REVIEW_PARAMS.contains(&k.as_str()))
        .map(|k| clean(k))
        .collect();
    unknown.sort();
    skips.extend(unknown);
    Some(skips)
}

/// What every rule GitHub applies to the base branch says (`--jq '.[]'`, one rule per line).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    /// (ruleset id, approving reviews) of every `pull_request` rule.
    pub pairs: Vec<(u64, u64)>,
    /// The first rule `--admin` would skip: a type outside [`SAFE_RULE_TYPES`], a `pull_request`
    /// rule that asks for resolved threads or a code owner, or a `required_status_checks` rule that
    /// asks for a branch up to date (`strict_required_status_checks_policy`).
    pub skip: Option<String>,
    /// The checks of every `required_status_checks` rule.
    pub checks: Vec<RequiredCheck>,
}

impl Rules {
    /// `None` when a line is not a rule as the bash reads one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let empty = Map::new();
        let (mut pairs, mut skips, mut checks) = (Vec::new(), Vec::new(), Vec::new());
        for line in python_lines(text) {
            let r: Value = serde_json::from_str(line).ok()?;
            let r = r.as_object()?;
            let kind = r.get("type")?.as_str()?;
            let params = match r.get("parameters") {
                None | Some(Value::Null) => &empty,
                Some(Value::Object(params)) => params,
                Some(_) => return None,
            };
            if !SAFE_RULE_TYPES.contains(&kind) {
                skips.push(clean(kind));
            }
            if kind == "pull_request" {
                let id = whole(r.get("ruleset_id")?, BELOW_2_31)?;
                let n = whole(params.get("required_approving_review_count")?, BELOW_2_31)?;
                pairs.push((u64::try_from(id).ok()?, u64::try_from(n).ok()?));
                skips.extend(review_rule_skips(params)?);
            } else if kind == "required_status_checks" {
                let required = params.get("required_status_checks")?.as_array()?;
                match params.get("strict_required_status_checks_policy") {
                    None | Some(Value::Bool(false)) => {}
                    Some(Value::Bool(true)) => {
                        skips.push("strict_required_status_checks_policy".to_string());
                    }
                    Some(_) => return None,
                }
                for c in required {
                    let c = c.as_object()?;
                    let name = c.get("context")?.as_str()?.to_string();
                    let app = app_id(c.get("integration_id"))?;
                    checks.push(RequiredCheck { name, app });
                }
            }
        }
        Some(Self { pairs, skip: skips.into_iter().next(), checks })
    }
}

/// What the base branch requires, read live when the gate runs (bash `base_requirement`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseRules {
    pub base: String,
    pub classic: Classic,
    pub rules: Rules,
}

impl BaseRules {
    /// The approving reviews the rules require: the largest count of a `pull_request` rule.
    #[must_use]
    pub fn rules_count(&self) -> u64 {
        self.rules.pairs.iter().map(|(_, n)| *n).max().unwrap_or(0)
    }

    /// The approving reviews the base requires: the larger of the two sources (bash `ROUTE_N`).
    #[must_use]
    pub fn required(&self) -> u64 {
        self.classic.count.max(self.rules_count())
    }

    /// The first rule `--admin` would skip, the classic protection's before the rules'.
    #[must_use]
    pub fn skip(&self) -> Option<Skip> {
        if let Some(name) = &self.classic.skip {
            return Some(Skip { name: name.clone(), found_in: "branch protection" });
        }
        self.rules.skip.clone().map(|name| Skip { name, found_in: "rules" })
    }

    /// Every check the base requires, the classic protection's first, each pair of name and app
    /// once.
    #[must_use]
    pub fn checks(&self) -> Vec<RequiredCheck> {
        let mut want: Vec<RequiredCheck> = Vec::new();
        for c in self.classic.checks.iter().chain(&self.rules.checks) {
            if !want.contains(c) {
                want.push(c.clone());
            }
        }
        want
    }
}

/// Who a ruleset lets bypass it, as far as the gate can tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bypassers {
    /// The admin role.
    AdminRole,
    /// These accounts, by id, as decimal text. Teams, apps and organization admins are not counted:
    /// the gate cannot tell whether they include it.
    Users(Vec<String>),
}

impl Bypassers {
    /// `gh api repos/R/rulesets/ID --jq .bypass_actors`. `None` when it is not a list of objects with
    /// a text `actor_type`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let actors: Value = serde_json::from_str(text).ok()?;
        let mut role = false;
        let mut users = Vec::new();
        for a in actors.as_array()? {
            let kind = a.get("actor_type")?.as_str()?;
            let id = a.get("actor_id").and_then(|i| whole(i, None));
            match (kind, id) {
                ("RepositoryRole", Some(ADMIN_ROLE)) => role = true,
                ("User", Some(id)) => users.push(id.to_string()),
                _ => {}
            }
        }
        Some(if role { Self::AdminRole } else { Self::Users(users) })
    }
}

/// What the required checks of path B came to at the head (bash `required_at_head`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Every required check reported and ended success, neutral or skipped.
    Passed,
    /// This check (its name cleaned) has no run and no status at the head.
    Missing(String),
    /// A run of this check is not completed, or its status is pending.
    Running(String),
    /// A run of this check ended with the second text, or its status is that text.
    Failed(String, String),
}

/// Which answer of `required_at_head` did not parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unparsed {
    CheckRuns,
    Statuses,
}

/// A conclusion GitHub counts as a pass for a required check.
const PASSING: [&str; 3] = ["success", "neutral", "skipped"];

struct Run {
    name: String,
    status: String,
    conclusion: Option<String>,
    app: Option<i128>,
}

struct Mark {
    context: String,
    state: String,
}

fn runs(text: &str) -> Option<Vec<Run>> {
    python_lines(text)
        .into_iter()
        .map(|line| {
            let r: Value = serde_json::from_str(line).ok()?;
            let r = r.as_object()?;
            let conclusion = match r.get("conclusion")? {
                Value::Null => None,
                Value::String(c) => Some(c.clone()),
                _ => return None,
            };
            let app = match r.get("app_id")? {
                Value::Null => None,
                n => Some(app_id(Some(n))??),
            };
            Some(Run {
                name: r.get("name")?.as_str()?.to_string(),
                status: r.get("status")?.as_str()?.to_string(),
                conclusion,
                app,
            })
        })
        .collect()
}

fn marks(text: &str) -> Option<Vec<Mark>> {
    python_lines(text)
        .into_iter()
        .map(|line| {
            let s: Value = serde_json::from_str(line).ok()?;
            let s = s.as_object()?;
            Some(Mark {
                context: s.get("context")?.as_str()?.to_string(),
                state: s.get("state")?.as_str()?.to_string(),
            })
        })
        .collect()
}

/// Compares the checks `want` with the check runs (`--jq '.check_runs[] | {name, status,
/// conclusion, app_id: .app.id}'`) and the commit statuses (`--jq '.statuses[] | {context,
/// state}'`) at the head, in the bash order: the runs are parsed first, then the statuses, then
/// each wanted check in turn, its runs before its statuses, and the first one that is not a pass
/// is the verdict.
pub fn judge(
    want: &[RequiredCheck],
    runs_text: &str,
    statuses_text: &str,
) -> Result<Verdict, Unparsed> {
    let runs = runs(runs_text).ok_or(Unparsed::CheckRuns)?;
    let marks = marks(statuses_text).ok_or(Unparsed::Statuses)?;
    for check in want {
        let name = || clean(&check.name);
        let mine: Vec<&Run> = runs
            .iter()
            .filter(|r| r.name == check.name && (check.app.is_none() || r.app == check.app))
            .collect();
        let theirs: Vec<&Mark> = if check.app.is_none() {
            marks.iter().filter(|m| m.context == check.name).collect()
        } else {
            Vec::new()
        };
        if mine.is_empty() && theirs.is_empty() {
            return Ok(Verdict::Missing(name()));
        }
        for run in mine {
            if run.status != "completed" {
                return Ok(Verdict::Running(name()));
            }
            let ended = run.conclusion.as_deref().filter(|c| !c.is_empty()).unwrap_or("null");
            if !PASSING.contains(&ended) {
                return Ok(Verdict::Failed(name(), clean(ended)));
            }
        }
        for mark in theirs {
            if mark.state == "pending" {
                return Ok(Verdict::Running(name()));
            }
            if mark.state != "success" {
                return Ok(Verdict::Failed(name(), clean(&mark.state)));
            }
        }
    }
    Ok(Verdict::Passed)
}

/// The refusals of paths A and B, and of the reads every route makes, each with the text of its bash
/// line. A refusal that is a fact saying no is bash `refuse3` and exits 3; one that is a fact nobody
/// could read is a `die` and exits 1. The review route's own two refusals are
/// [`crate::UpdateRefusal::NoStandingApproval`] and [`crate::UpdateRefusal::ReviewsUnreadable`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum OwnRefusal {
    /// bash `own_ready`: `refuse3 "$verb" "$pr" "it is yours and still a draft. ..."`
    #[error(
        "will not {action} #{pr}: it is yours and still a draft. Mark it ready for review when it is."
    )]
    Draft { action: Action, pr: PrNumber },
    /// bash `own_ready`: `refuse3 "$verb" "$pr" "it is yours and does not carry the $OWN_PR_LABEL label, ..."`
    #[error(
        "will not {action} #{pr}: it is yours and does not carry the {label} label, which is how you say it is finished. Add the label when it is.",
        label = OWN_PR_LABEL
    )]
    Unlabelled { action: Action, pr: PrNumber },
    /// bash `own_ready`: `could not read whether #$pr is a draft or carries the $OWN_PR_LABEL label, ...`
    #[error(
        "could not read whether #{pr} is a draft or carries the {label} label, so I will not {action} a pull request of yours on it",
        label = OWN_PR_LABEL
    )]
    ReadinessUnreadable { action: Action, pr: PrNumber },
    /// bash `approval_route`: `could not read the reviews of #$pr, so I cannot tell whether a review at ...`
    #[error(
        "could not read the reviews of #{pr}, so I cannot tell whether a review at {head_8} asks for changes, and will not {action} it"
    )]
    ReviewsUnreadable { action: Action, pr: PrNumber, head_8: String },
    /// bash `approval_route`: `refuse3 "$verb" "$pr" "it is yours and a review at ${head:0:8} asks for changes. ..."`
    #[error(
        "will not {action} #{pr}: it is yours and a review at {head_8} asks for changes. Answer that review first."
    )]
    ChangesRequested { action: Action, pr: PrNumber, head_8: String },
    /// bash `approval_route`, the review route where `reviewDecision` is empty: `refuse3 "$verb" "$pr" "a review at ${head:0:8} asks for changes. ..."`
    #[error(
        "will not {action} #{pr}: a review at {head_8} asks for changes. Answer that review first."
    )]
    ReviewChangesRequested { action: Action, pr: PrNumber, head_8: String },
    /// bash `approval_route`: `could not read the branch of #$pr, so I cannot tell who pushed to it ...`
    #[error(
        "could not read the branch of #{pr}, so I cannot tell who pushed to it and will not {action} it"
    )]
    HeadBranchUnreadable { action: Action, pr: PrNumber },
    /// bash `approval_route`: `refuse3 "$verb" "$pr" "it is yours, but its branch lives in another repository, ..."`
    #[error(
        "will not {action} #{pr}: it is yours, but its branch lives in another repository, where I cannot read who pushed to it. The maintainer has to merge it."
    )]
    BranchElsewhere { action: Action, pr: PrNumber },
    /// bash `approval_route`: `refuse3 "$verb" "$pr" "it is yours, and $f_actor pushed to its branch ..."`
    #[error(
        "will not {action} #{pr}: it is yours, and {actor} pushed to its branch ({kind} to {after_8}), not {account}. Somebody else may have pushed to it, so the maintainer has to merge it."
    )]
    ForeignPush {
        action: Action,
        pr: PrNumber,
        actor: String,
        kind: String,
        after_8: String,
        account: String,
    },
    /// bash `approval_route`: `could not read who pushed to the branch of #$pr up to ${head:0:8}, ...`
    #[error(
        "could not read who pushed to the branch of #{pr} up to {head_8}, so I will not {action} it"
    )]
    PushesUnreadable { action: Action, pr: PrNumber, head_8: String },
    /// bash `own_receipt_at_head`: `refuse3 "$2" "$1" "it is yours, and its receipt was earned at ${RECEIPT_HEAD:0:8}, not at its head ${3:0:8}. ..."`
    #[error(
        "will not {action} #{pr}: it is yours, and its receipt was earned at {verified_8}, not at its head {head_8}. A pull request of yours takes only a receipt earned at its head, so verify it again."
    )]
    ReceiptNotAtHead { action: Action, pr: PrNumber, verified_8: String, head_8: String },
    /// bash `base_requirement`: `could not read the base branch of #$pr, so I cannot tell how many approving reviews ...`
    #[error(
        "could not read the base branch of #{pr}, so I cannot tell how many approving reviews it requires and will not {action} it"
    )]
    BaseUnreadable { action: Action, pr: PrNumber },
    /// bash `base_requirement`: `could not read the branch protection of $base, ...`
    #[error(
        "could not read the branch protection of {base}, so I cannot tell how many approving reviews it requires and will not {action} #{pr}:\n  {output}"
    )]
    ProtectionUnreadable { action: Action, pr: PrNumber, base: String, output: String },
    /// bash `base_requirement`: `could not read the rules of $base, ...`
    #[error(
        "could not read the rules of {base}, so I cannot tell how many approving reviews they require and will not {action} #{pr}:\n  {output}"
    )]
    RulesUnreadable { action: Action, pr: PrNumber, base: String, output: String },
    /// bash `approval_route`: `refuse3 "$verb" "$pr" "it is yours, and ${BASE_SKIP%%...} in the ... of $ROUTE_BASE is a rule --admin would skip. ..."`,
    /// and the same words from `cmd_merge` when its own read of the rules finds a merge queue.
    #[error(
        "will not {action} #{pr}: it is yours, and {name} in the {found_in} of {base} is a rule --admin would skip. The maintainer has to merge it."
    )]
    SkippedRule { action: Action, pr: PrNumber, name: String, found_in: &'static str, base: String },
    /// bash `approval_route`: `refuse3 "$verb" "$pr" "it is yours, $ROUTE_BASE requires $ROUTE_N approving review(s) ..., and $ACCOUNT is not an admin ..."`
    #[error(
        "will not {action} #{pr}: it is yours, {base} requires {required} approving review(s) (branch protection {classic}, rules {rules}), and {account} is not an admin of {slug}, so nothing exempts it. Somebody else has to approve it."
    )]
    NotAdmin {
        action: Action,
        pr: PrNumber,
        base: String,
        required: u64,
        classic: u64,
        rules: u64,
        account: String,
        slug: String,
    },
    /// bash `approval_route`: `could not read whether $ACCOUNT is an admin of $REPO_SLUG, ...`
    #[error(
        "could not read whether {account} is an admin of {slug}, so I will not {action} #{pr} past the {required} approving review(s) {base} requires"
    )]
    AdminUnreadable {
        action: Action,
        pr: PrNumber,
        account: String,
        slug: String,
        required: u64,
        base: String,
    },
    /// bash `approval_route`: `refuse3 "$verb" "$pr" "it is yours, and the branch protection of $base ... enforces them on admins too. ..."`
    #[error(
        "will not {action} #{pr}: it is yours, and the branch protection of {base} requires {classic} approving review(s) and enforces them on admins too. Somebody else has to approve it."
    )]
    AdminsEnforced { action: Action, pr: PrNumber, base: String, classic: u64 },
    /// bash `approval_route`: `could not read whether the branch protection of $base exempts admins, ...`
    #[error(
        "could not read whether the branch protection of {base} exempts admins, so I will not {action} #{pr} past its {classic} approving review(s)"
    )]
    EnforceUnreadable { action: Action, pr: PrNumber, base: String, classic: u64 },
    /// bash `approval_route`: `could not read ruleset $id of $REPO_SLUG, ...`
    #[error(
        "could not read ruleset {id} of {slug}, so I cannot tell whether it exempts {account} and will not {action} #{pr}:\n  {output}"
    )]
    RulesetUnreadable {
        action: Action,
        pr: PrNumber,
        id: u64,
        slug: String,
        account: String,
        output: String,
    },
    /// bash `approval_route`: `refuse3 "$verb" "$pr" "it is yours, and ruleset $id requires $n approving review(s) on $base and lists neither ..."`
    #[error(
        "will not {action} #{pr}: it is yours, and ruleset {id} requires {required} approving review(s) on {base} and lists neither the admin role nor {account} as a bypass actor. Somebody else has to approve it."
    )]
    RulesetNoBypass {
        action: Action,
        pr: PrNumber,
        id: u64,
        required: u64,
        base: String,
        account: String,
    },
    /// bash `approval_route`: `could not read the id of $ACCOUNT, ...`
    #[error(
        "could not read the id of {account}, so I cannot tell whether ruleset {id} lists it as a bypass actor and will not {action} #{pr}"
    )]
    UserIdUnreadable { action: Action, pr: PrNumber, account: String, id: u64 },
    /// bash `required_at_head`: `$ROUTE_BASE names no required check, so --admin would merge #$pr ...`
    #[error(
        "{base} names no required check, so --admin would merge #{pr} with nothing proven at {head_8}"
    )]
    NoRequiredCheck { pr: PrNumber, base: String, head_8: String },
    /// bash `required_at_head`: `could not read the check runs of ${head:0:8}, and --admin would merge #$pr past ...`
    #[error(
        "could not read the check runs of {head_8}, and --admin would merge #{pr} past any required check nobody read:\n  {output}"
    )]
    CheckRunsUnreadable { pr: PrNumber, head_8: String, output: String },
    /// bash `required_at_head`: `could not read the commit statuses of ${head:0:8}, and --admin would merge #$pr past ...`
    #[error(
        "could not read the commit statuses of {head_8}, and --admin would merge #{pr} past any required check nobody read:\n  {output}"
    )]
    StatusesUnreadable { pr: PrNumber, head_8: String, output: String },
    /// bash `required_at_head`: `#$pr: the required check '$name' has not reported at ${head:0:8}, ...`
    #[error(
        "#{pr}: the required check '{name}' has not reported at {head_8}, and --admin would merge past it"
    )]
    RequiredMissing { pr: PrNumber, name: String, head_8: String },
    /// bash `required_at_head`: `#$pr: the required check '$name' is still running at ${head:0:8}, ...`
    #[error(
        "#{pr}: the required check '{name}' is still running at {head_8}, and --admin would merge past it"
    )]
    RequiredRunning { pr: PrNumber, name: String, head_8: String },
    /// bash `required_at_head`: `#$pr: the required check '$name' ended '$how' at ${head:0:8}, ...`
    #[error(
        "#{pr}: the required check '{name}' ended '{how}' at {head_8}, and --admin would merge past it"
    )]
    RequiredFailed { pr: PrNumber, name: String, how: String, head_8: String },
    /// bash `reserved_clear`: `RESERVED_PATHS names no path, ...`
    #[error(
        "RESERVED_PATHS names no path, so I cannot tell which paths the maintainer keeps and will not {action} #{pr} past the {required} approving review(s) {base} requires. List them in profile.env."
    )]
    ReservedUnset { action: Action, pr: PrNumber, required: u64, base: String },
    /// bash `reserved_clear`: `could not read #$pr from GitHub, so I cannot tell which paths it changes ...`
    #[error(
        "could not read #{pr} from GitHub, so I cannot tell which paths it changes and will not {action} it"
    )]
    ReservedFactsUnreadable { action: Action, pr: PrNumber },
    /// bash `reserved_clear`: `the head of #$pr is not ${head:0:8} any more (GitHub says ${seen:0:8}), ...`
    #[error(
        "the head of #{pr} is not {head_8} any more (GitHub says {seen_8}), so the files I read may describe another commit, and I will not {action} it"
    )]
    ReservedHeadMoved { action: Action, pr: PrNumber, head_8: String, seen_8: String },
    /// bash `reserved_clear`: `could not read the changed files of #$pr, so I cannot tell which paths it changes ...`
    #[error(
        "could not read the changed files of #{pr}, so I cannot tell which paths it changes and will not {action} it"
    )]
    ReservedFilesUnreadable { action: Action, pr: PrNumber },
    /// bash `reserved_clear`: `the changed files of #$pr name ... twice, ...`
    #[error(
        "the changed files of #{pr} name {name} twice, so the pages overlapped and a file may be missing, and I will not {action} it"
    )]
    ReservedFilesRepeated { action: Action, pr: PrNumber, name: String },
    /// bash `reserved_clear`: `the changed files of #$pr came back incomplete (read ..., GitHub counts ...; ...`
    #[error(
        "the changed files of #{pr} came back incomplete (read {got}, GitHub counts {want}; it lists at most 3000), so I cannot tell which paths it changes and will not {action} it"
    )]
    ReservedFilesIncomplete { action: Action, pr: PrNumber, got: usize, want: u64 },
    /// bash `reserved_clear`: `refuse3 "$verb" "$pr" "it is yours, and it $what, which RESERVED_PATHS keeps ..."`
    /// `what` is `changes <path>` or `renames <path> away`, `more` is empty or ` (reserved paths in all: N)`.
    #[error(
        "will not {action} #{pr}: it is yours, and it {what}, which RESERVED_PATHS keeps for the maintainer (pattern {glob}){more}. The maintainer has to merge it."
    )]
    ReservedPath { action: Action, pr: PrNumber, what: String, glob: String, more: String },
}

impl OwnRefusal {
    /// The process exit code: 3 for a fact that says no (bash `refuse3`), 1 for one nobody could read.
    /// No `_` arm, so a new variant fails to compile until it says which.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Draft { .. }
            | Self::Unlabelled { .. }
            | Self::ChangesRequested { .. }
            | Self::ReviewChangesRequested { .. }
            | Self::BranchElsewhere { .. }
            | Self::ForeignPush { .. }
            | Self::ReceiptNotAtHead { .. }
            | Self::SkippedRule { .. }
            | Self::NotAdmin { .. }
            | Self::AdminsEnforced { .. }
            | Self::RulesetNoBypass { .. }
            | Self::ReservedPath { .. } => 3,
            Self::ReadinessUnreadable { .. }
            | Self::ReviewsUnreadable { .. }
            | Self::HeadBranchUnreadable { .. }
            | Self::PushesUnreadable { .. }
            | Self::BaseUnreadable { .. }
            | Self::ProtectionUnreadable { .. }
            | Self::RulesUnreadable { .. }
            | Self::AdminUnreadable { .. }
            | Self::EnforceUnreadable { .. }
            | Self::RulesetUnreadable { .. }
            | Self::UserIdUnreadable { .. }
            | Self::NoRequiredCheck { .. }
            | Self::CheckRunsUnreadable { .. }
            | Self::StatusesUnreadable { .. }
            | Self::RequiredMissing { .. }
            | Self::RequiredRunning { .. }
            | Self::RequiredFailed { .. }
            | Self::ReservedUnset { .. }
            | Self::ReservedFactsUnreadable { .. }
            | Self::ReservedHeadMoved { .. }
            | Self::ReservedFilesUnreadable { .. }
            | Self::ReservedFilesRepeated { .. }
            | Self::ReservedFilesIncomplete { .. } => 1,
        }
    }
}

#[cfg(test)]
pub(crate) fn samples() -> Vec<(OwnRefusal, String)> {
    let pr = || PrNumber::parse("7").unwrap();
    let a = Action::Merge;
    let v = |name: &str| format!("\u{27e6}{name}\u{27e7}");
    vec![
        (OwnRefusal::Draft { action: a, pr: pr() }, "will not merge #7: it is yours and still a draft. Mark it ready for review when it is.".to_string()),
        (OwnRefusal::Unlabelled { action: Action::Update, pr: pr() }, "will not update #7: it is yours and does not carry the ready-to-merge label, which is how you say it is finished. Add the label when it is.".to_string()),
        (OwnRefusal::ReadinessUnreadable { action: a, pr: pr() }, "could not read whether #7 is a draft or carries the ready-to-merge label, so I will not merge a pull request of yours on it".to_string()),
        (OwnRefusal::ReviewsUnreadable { action: a, pr: pr(), head_8: v("head_8") }, "could not read the reviews of #7, so I cannot tell whether a review at ⟦head_8⟧ asks for changes, and will not merge it".to_string()),
        (OwnRefusal::ChangesRequested { action: a, pr: pr(), head_8: v("head_8") }, "will not merge #7: it is yours and a review at ⟦head_8⟧ asks for changes. Answer that review first.".to_string()),
        (OwnRefusal::HeadBranchUnreadable { action: a, pr: pr() }, "could not read the branch of #7, so I cannot tell who pushed to it and will not merge it".to_string()),
        (OwnRefusal::BranchElsewhere { action: a, pr: pr() }, "will not merge #7: it is yours, but its branch lives in another repository, where I cannot read who pushed to it. The maintainer has to merge it.".to_string()),
        (OwnRefusal::ForeignPush { action: a, pr: pr(), actor: v("actor"), kind: v("kind"), after_8: v("after_8"), account: v("account") }, "will not merge #7: it is yours, and ⟦actor⟧ pushed to its branch (⟦kind⟧ to ⟦after_8⟧), not ⟦account⟧. Somebody else may have pushed to it, so the maintainer has to merge it.".to_string()),
        (OwnRefusal::PushesUnreadable { action: a, pr: pr(), head_8: v("head_8") }, "could not read who pushed to the branch of #7 up to ⟦head_8⟧, so I will not merge it".to_string()),
        (OwnRefusal::ReceiptNotAtHead { action: Action::Update, pr: pr(), verified_8: v("verified_8"), head_8: v("head_8") }, "will not update #7: it is yours, and its receipt was earned at ⟦verified_8⟧, not at its head ⟦head_8⟧. A pull request of yours takes only a receipt earned at its head, so verify it again.".to_string()),
        (OwnRefusal::BaseUnreadable { action: a, pr: pr() }, "could not read the base branch of #7, so I cannot tell how many approving reviews it requires and will not merge it".to_string()),
        (OwnRefusal::ProtectionUnreadable { action: a, pr: pr(), base: v("base"), output: v("output") }, "could not read the branch protection of ⟦base⟧, so I cannot tell how many approving reviews it requires and will not merge #7:\n  ⟦output⟧".to_string()),
        (OwnRefusal::RulesUnreadable { action: a, pr: pr(), base: v("base"), output: v("output") }, "could not read the rules of ⟦base⟧, so I cannot tell how many approving reviews they require and will not merge #7:\n  ⟦output⟧".to_string()),
        (OwnRefusal::SkippedRule { action: Action::Update, pr: pr(), name: v("name"), found_in: "rules", base: v("base") }, "will not update #7: it is yours, and ⟦name⟧ in the rules of ⟦base⟧ is a rule --admin would skip. The maintainer has to merge it.".to_string()),
        (OwnRefusal::NotAdmin { action: a, pr: pr(), base: v("base"), required: 2, classic: 1, rules: 2, account: v("account"), slug: v("slug") }, "will not merge #7: it is yours, ⟦base⟧ requires 2 approving review(s) (branch protection 1, rules 2), and ⟦account⟧ is not an admin of ⟦slug⟧, so nothing exempts it. Somebody else has to approve it.".to_string()),
        (OwnRefusal::AdminUnreadable { action: a, pr: pr(), account: v("account"), slug: v("slug"), required: 1, base: v("base") }, "could not read whether ⟦account⟧ is an admin of ⟦slug⟧, so I will not merge #7 past the 1 approving review(s) ⟦base⟧ requires".to_string()),
        (OwnRefusal::AdminsEnforced { action: a, pr: pr(), base: v("base"), classic: 1 }, "will not merge #7: it is yours, and the branch protection of ⟦base⟧ requires 1 approving review(s) and enforces them on admins too. Somebody else has to approve it.".to_string()),
        (OwnRefusal::EnforceUnreadable { action: a, pr: pr(), base: v("base"), classic: 1 }, "could not read whether the branch protection of ⟦base⟧ exempts admins, so I will not merge #7 past its 1 approving review(s)".to_string()),
        (OwnRefusal::RulesetUnreadable { action: a, pr: pr(), id: 9, slug: v("slug"), account: v("account"), output: v("output") }, "could not read ruleset 9 of ⟦slug⟧, so I cannot tell whether it exempts ⟦account⟧ and will not merge #7:\n  ⟦output⟧".to_string()),
        (OwnRefusal::RulesetNoBypass { action: a, pr: pr(), id: 9, required: 1, base: v("base"), account: v("account") }, "will not merge #7: it is yours, and ruleset 9 requires 1 approving review(s) on ⟦base⟧ and lists neither the admin role nor ⟦account⟧ as a bypass actor. Somebody else has to approve it.".to_string()),
        (OwnRefusal::UserIdUnreadable { action: a, pr: pr(), account: v("account"), id: 9 }, "could not read the id of ⟦account⟧, so I cannot tell whether ruleset 9 lists it as a bypass actor and will not merge #7".to_string()),
        (OwnRefusal::NoRequiredCheck { pr: pr(), base: v("base"), head_8: v("head_8") }, "⟦base⟧ names no required check, so --admin would merge #7 with nothing proven at ⟦head_8⟧".to_string()),
        (OwnRefusal::CheckRunsUnreadable { pr: pr(), head_8: v("head_8"), output: v("output") }, "could not read the check runs of ⟦head_8⟧, and --admin would merge #7 past any required check nobody read:\n  ⟦output⟧".to_string()),
        (OwnRefusal::StatusesUnreadable { pr: pr(), head_8: v("head_8"), output: v("output") }, "could not read the commit statuses of ⟦head_8⟧, and --admin would merge #7 past any required check nobody read:\n  ⟦output⟧".to_string()),
        (OwnRefusal::RequiredMissing { pr: pr(), name: v("name"), head_8: v("head_8") }, "#7: the required check '⟦name⟧' has not reported at ⟦head_8⟧, and --admin would merge past it".to_string()),
        (OwnRefusal::RequiredRunning { pr: pr(), name: v("name"), head_8: v("head_8") }, "#7: the required check '⟦name⟧' is still running at ⟦head_8⟧, and --admin would merge past it".to_string()),
        (OwnRefusal::RequiredFailed { pr: pr(), name: v("name"), how: v("how"), head_8: v("head_8") }, "#7: the required check '⟦name⟧' ended '⟦how⟧' at ⟦head_8⟧, and --admin would merge past it".to_string()),
        (OwnRefusal::ReviewChangesRequested { action: a, pr: pr(), head_8: v("head_8") }, "will not merge #7: a review at ⟦head_8⟧ asks for changes. Answer that review first.".to_string()),
        (OwnRefusal::ReservedUnset { action: a, pr: pr(), required: 1, base: v("base") }, "RESERVED_PATHS names no path, so I cannot tell which paths the maintainer keeps and will not merge #7 past the 1 approving review(s) ⟦base⟧ requires. List them in profile.env.".to_string()),
        (OwnRefusal::ReservedFactsUnreadable { action: a, pr: pr() }, "could not read #7 from GitHub, so I cannot tell which paths it changes and will not merge it".to_string()),
        (OwnRefusal::ReservedHeadMoved { action: a, pr: pr(), head_8: v("head_8"), seen_8: v("seen_8") }, "the head of #7 is not ⟦head_8⟧ any more (GitHub says ⟦seen_8⟧), so the files I read may describe another commit, and I will not merge it".to_string()),
        (OwnRefusal::ReservedFilesUnreadable { action: a, pr: pr() }, "could not read the changed files of #7, so I cannot tell which paths it changes and will not merge it".to_string()),
        (OwnRefusal::ReservedFilesRepeated { action: a, pr: pr(), name: v("name") }, "the changed files of #7 name ⟦name⟧ twice, so the pages overlapped and a file may be missing, and I will not merge it".to_string()),
        (OwnRefusal::ReservedFilesIncomplete { action: a, pr: pr(), got: 1, want: 2 }, "the changed files of #7 came back incomplete (read 1, GitHub counts 2; it lists at most 3000), so I cannot tell which paths it changes and will not merge it".to_string()),
        (OwnRefusal::ReservedPath { action: Action::Update, pr: pr(), what: v("what"), glob: v("glob"), more: v("more") }, "will not update #7: it is yours, and it ⟦what⟧, which RESERVED_PATHS keeps for the maintainer (pattern ⟦glob⟧)⟦more⟧. The maintainer has to merge it.".to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The position of a variant in `samples()`; no `_` arm, so a new variant fails to compile here
    /// until it has an index and a row.
    fn rank(value: &OwnRefusal) -> usize {
        match value {
            OwnRefusal::Draft { .. } => 0,
            OwnRefusal::Unlabelled { .. } => 1,
            OwnRefusal::ReadinessUnreadable { .. } => 2,
            OwnRefusal::ReviewsUnreadable { .. } => 3,
            OwnRefusal::ChangesRequested { .. } => 4,
            OwnRefusal::HeadBranchUnreadable { .. } => 5,
            OwnRefusal::BranchElsewhere { .. } => 6,
            OwnRefusal::ForeignPush { .. } => 7,
            OwnRefusal::PushesUnreadable { .. } => 8,
            OwnRefusal::ReceiptNotAtHead { .. } => 9,
            OwnRefusal::BaseUnreadable { .. } => 10,
            OwnRefusal::ProtectionUnreadable { .. } => 11,
            OwnRefusal::RulesUnreadable { .. } => 12,
            OwnRefusal::SkippedRule { .. } => 13,
            OwnRefusal::NotAdmin { .. } => 14,
            OwnRefusal::AdminUnreadable { .. } => 15,
            OwnRefusal::AdminsEnforced { .. } => 16,
            OwnRefusal::EnforceUnreadable { .. } => 17,
            OwnRefusal::RulesetUnreadable { .. } => 18,
            OwnRefusal::RulesetNoBypass { .. } => 19,
            OwnRefusal::UserIdUnreadable { .. } => 20,
            OwnRefusal::NoRequiredCheck { .. } => 21,
            OwnRefusal::CheckRunsUnreadable { .. } => 22,
            OwnRefusal::StatusesUnreadable { .. } => 23,
            OwnRefusal::RequiredMissing { .. } => 24,
            OwnRefusal::RequiredRunning { .. } => 25,
            OwnRefusal::RequiredFailed { .. } => 26,
            OwnRefusal::ReviewChangesRequested { .. } => 27,
            OwnRefusal::ReservedUnset { .. } => 28,
            OwnRefusal::ReservedFactsUnreadable { .. } => 29,
            OwnRefusal::ReservedHeadMoved { .. } => 30,
            OwnRefusal::ReservedFilesUnreadable { .. } => 31,
            OwnRefusal::ReservedFilesRepeated { .. } => 32,
            OwnRefusal::ReservedFilesIncomplete { .. } => 33,
            OwnRefusal::ReservedPath { .. } => 34,
        }
    }

    #[test]
    fn every_variant_has_exactly_one_sample() {
        let table = samples();
        assert_eq!(table.len(), 35, "one row per variant");
        for (at, (value, _)) in table.iter().enumerate() {
            assert_eq!(rank(value), at, "row {at} is out of order: {value:?}");
        }
    }

    #[test]
    fn every_variant_prints_the_text_of_its_bash_line() {
        for (value, bash) in samples() {
            assert_eq!(value.to_string(), bash, "{value:?}");
        }
    }

    #[test]
    fn every_static_line_is_a_line_of_a_die_or_refuse3_in_the_bash_gate() {
        let texts: Vec<String> = samples().into_iter().map(|(_, text)| text).collect();
        crate::anchor::check_static_lines(&texts);
    }

    #[test]
    fn a_fact_that_says_no_exits_3_and_one_nobody_could_read_exits_1() {
        for (value, text) in samples() {
            let refuse3 = text.starts_with("will not ");
            assert_eq!(value.exit_code(), if refuse3 { 3 } else { 1 }, "{value:?}");
        }
    }

    #[test]
    fn readiness_reads_the_draft_flag_and_the_label_and_refuses_any_other_shape() {
        let ready = r#"{"isDraft":false,"labels":[{"name":"bug"},{"name":"ready-to-merge"}]}"#;
        assert_eq!(Readiness::parse(ready), Some(Readiness::Ready));
        let draft = r#"{"isDraft":true,"labels":[{"name":"ready-to-merge"}]}"#;
        assert_eq!(Readiness::parse(draft), Some(Readiness::Draft));
        assert_eq!(
            Readiness::parse(r#"{"isDraft":false,"labels":[]}"#),
            Some(Readiness::Unlabelled)
        );
        // The label is matched whole and in its case, as the bash's `in` does.
        for other in ["Ready-To-Merge", "ready-to-merge ", "ready"] {
            let text = format!(r#"{{"isDraft":false,"labels":[{{"name":"{other}"}}]}}"#);
            assert_eq!(Readiness::parse(&text), Some(Readiness::Unlabelled), "{other}");
        }
        for bad in [
            "",
            "[]",
            r#"{"isDraft":"false","labels":[]}"#,
            r#"{"isDraft":false,"labels":{}}"#,
            r#"{"isDraft":false,"labels":["ready-to-merge"]}"#,
            r#"{"isDraft":false,"labels":[{"name":7}]}"#,
            r#"{"isDraft":false}"#,
            r#"{"labels":[]}"#,
        ] {
            assert_eq!(Readiness::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_change_request_at_the_head_counts() {
        let r = |state: &str, at: Option<&str>| Review {
            user: "alice".into(),
            state: state.into(),
            commit_id: at.map(str::to_string),
        };
        let reviews = [
            r("CHANGES_REQUESTED", Some("old")),
            r("APPROVED", Some("head")),
            r("DISMISSED", Some("head")),
            r("CHANGES_REQUESTED", None),
        ];
        assert_eq!(changes_requested_at(&reviews, "head"), 0);
        assert_eq!(changes_requested_at(&[r("CHANGES_REQUESTED", Some("head"))], "head"), 1);
    }

    fn check(name: &str, app: Option<i128>) -> RequiredCheck {
        RequiredCheck { name: name.into(), app }
    }

    #[test]
    fn branch_not_protected_is_no_protection_and_every_other_failure_is_unreadable() {
        let fail = |output: &str| Err(GhFailure { exit: 1, output: output.into() });
        let read = |text: &str| Classic::read(Ok(text.into()));
        assert_eq!(
            read(r#"{"required_pull_request_reviews":{"required_approving_review_count":2}}"#),
            Ok(Classic { count: 2, enforce: None, skip: None, checks: vec![] })
        );
        assert_eq!(
            Classic::read(fail(
                r#"{"message":"Branch not protected"}gh: Branch not protected (HTTP 404)"#
            )),
            Ok(Classic::unprotected())
        );
        for output in [
            "gh: Not Found (HTTP 404)",
            "gh: Branch not protected (HTTP 404) and more",
            "gh: Server Error (HTTP 502)",
            "",
        ] {
            assert_eq!(Classic::read(fail(output)), Err(output.to_string()), "{output}");
        }
        // A protection with no review requirement requires none.
        assert_eq!(read("{}"), Ok(Classic::unprotected()));
        assert_eq!(read(r#"{"required_pull_request_reviews":null}"#), Ok(Classic::unprotected()));
        for text in [
            r#"{"required_pull_request_reviews":{}}"#,
            r#"{"required_pull_request_reviews":{"required_approving_review_count":true}}"#,
            r#"{"required_pull_request_reviews":{"required_approving_review_count":-1}}"#,
            r#"{"required_pull_request_reviews":{"required_approving_review_count":1.5}}"#,
            r#"{"required_pull_request_reviews":{"required_approving_review_count":2147483648}}"#,
            r#"{"required_pull_request_reviews":{"required_approving_review_count":1,"require_code_owner_reviews":null}}"#,
            r#"{"required_pull_request_reviews":[]}"#,
            r#"{"required_conversation_resolution":{}}"#,
            r#"{"required_conversation_resolution":{"enabled":"yes"}}"#,
            r#"{"lock_branch":{}}"#,
            r#"{"lock_branch":true}"#,
            r#"{"required_status_checks":[]}"#,
            r#"{"required_status_checks":{"contexts":"ci"}}"#,
            r#"{"required_status_checks":{"contexts":[7]}}"#,
            r#"{"required_status_checks":{"checks":[{"context":"ci","app_id":true}]}}"#,
            r#"{"required_status_checks":{"checks":[{"app_id":1}]}}"#,
            "[]",
            "",
        ] {
            assert_eq!(read(text), Err(text.to_string()), "{text}");
        }
    }

    #[test]
    fn the_classic_protection_names_what_admin_would_skip_and_the_checks_it_requires() {
        let p = Classic::read(Ok(r#"{
            "required_pull_request_reviews":{"required_approving_review_count":1,"require_code_owner_reviews":true},
            "enforce_admins":{"enabled":false},
            "required_conversation_resolution":{"enabled":true},
            "required_status_checks":{"contexts":["ci","lint","old"],"checks":[{"context":"ci","app_id":15368},{"context":"lint","app_id":null}]}
        }"#
        .into()))
        .unwrap();
        assert_eq!(p.count, 1);
        assert_eq!(p.enforce, Some(false));
        // Conversations first, as the bash lists them.
        assert_eq!(p.skip.as_deref(), Some("required_conversation_resolution"));
        assert_eq!(
            p.checks,
            vec![check("ci", Some(15368)), check("lint", None), check("old", None)]
        );
        let owners = Classic::read(Ok(
            r#"{"required_pull_request_reviews":{"required_approving_review_count":1,"require_code_owner_reviews":true}}"#
                .into(),
        ))
        .unwrap();
        assert_eq!(owners.skip.as_deref(), Some("require_code_owner_reviews"));
        let locked = Classic::read(Ok(r#"{"lock_branch":{"enabled":true}}"#.into())).unwrap();
        assert_eq!(locked.skip.as_deref(), Some("lock_branch"));
        let open = Classic::read(Ok(r#"{"lock_branch":{"enabled":false}}"#.into())).unwrap();
        assert_eq!(open.skip, None);
        // A branch that must be up to date, signed commits and push restrictions: --admin skips all
        // three. A setting the gate does not know is one too, by its name.
        let skip = |text: &str| Classic::read(Ok(text.into())).unwrap().skip;
        assert_eq!(
            skip(r#"{"required_status_checks":{"strict":true,"contexts":[]}}"#).as_deref(),
            Some("required_status_checks.strict")
        );
        assert_eq!(skip(r#"{"required_status_checks":{"strict":false,"contexts":[]}}"#), None);
        assert_eq!(
            skip(r#"{"required_signatures":{"enabled":true}}"#).as_deref(),
            Some("required_signatures")
        );
        assert_eq!(skip(r#"{"required_signatures":{"enabled":false}}"#), None);
        assert_eq!(skip(r#"{"restrictions":{"users":[]}}"#).as_deref(), Some("restrictions"));
        assert_eq!(skip(r#"{"restrictions":null}"#), None);
        assert_eq!(skip(r#"{"zeta":1,"new\u0007rule":{}}"#).as_deref(), Some("new\\x07rule"));
        assert_eq!(
            skip(
                r#"{"allow_force_pushes":{"enabled":true},"required_linear_history":{"enabled":true}}"#
            ),
            None
        );
        for bad in [
            r#"{"required_status_checks":{"strict":"yes"}}"#,
            r#"{"required_status_checks":{"strict":null}}"#,
            r#"{"required_signatures":{}}"#,
            r#"{"required_signatures":true}"#,
        ] {
            assert!(Classic::read(Ok(bad.into())).is_err(), "{bad}");
        }
        // enforce_admins that is not an object with a boolean says nothing.
        for ea in [r#""yes""#, r#"{"enabled":"true"}"#, "{}", "null"] {
            let text = format!(r#"{{"enforce_admins":{ea}}}"#);
            assert_eq!(Classic::read(Ok(text)).unwrap().enforce, None, "{ea}");
        }
    }

    #[test]
    fn a_rule_that_asks_for_a_branch_up_to_date_is_one_admin_would_skip() {
        let rsc = |strict: &str| {
            format!(
                r#"{{"type":"required_status_checks","ruleset_id":9,"parameters":{{"required_status_checks":[],"strict_required_status_checks_policy":{strict}}}}}"#
            )
        };
        assert_eq!(
            Rules::parse(&rsc("true")).unwrap().skip.as_deref(),
            Some("strict_required_status_checks_policy")
        );
        assert_eq!(Rules::parse(&rsc("false")).unwrap().skip, None);
        assert_eq!(Rules::parse(&rsc("null")), None);
        assert_eq!(Rules::parse(&rsc(r#""yes""#)), None);
    }

    #[test]
    fn every_push_to_the_branch_of_a_pull_request_of_ones_own_must_be_the_accounts() {
        let head = "b".repeat(40);
        let row = |kind: &str, actor: &str, after: &str| {
            format!(r#"{{"type":"{kind}","actor":{actor},"after":"{after}"}}"#)
        };
        let me = r#""TestUser""#;
        let mine = row("push", me, &head)
            + "\n"
            + &row("branch_creation", r#""testuser""#, &"a".repeat(40));
        assert_eq!(Pushers::parse(&mine, "testuser", &head), Some(Pushers::Own));
        // A commit's author and committer do not appear here at all: only who pushed it.
        let other =
            row("push", me, &head) + "\n" + &row("force_push", r#""mallory""#, &"a".repeat(40));
        assert_eq!(
            Pushers::parse(&other, "testuser", &head),
            Some(Pushers::Foreign {
                actor: "mallory".into(),
                kind: "force_push".into(),
                after_8: "aaaaaaaa".into()
            })
        );
        assert_eq!(
            Pushers::parse(&row("push", "null", &head), "testuser", &head),
            Some(Pushers::Foreign {
                actor: "nobody GitHub knows".into(),
                kind: "push".into(),
                after_8: "bbbbbbbb".into()
            })
        );
        assert!(matches!(
            Pushers::parse(&row("push", r#""web-flow""#, &head), "testuser", &head),
            Some(Pushers::Foreign { .. })
        ));
        // Nothing listed, a newest push that left another commit, a deletion, another shape: no answer.
        assert_eq!(Pushers::parse("", "testuser", &head), None);
        assert_eq!(Pushers::parse(&row("push", me, &"c".repeat(40)), "testuser", &head), None);
        // A deletion leaves no commit, so a branch deleted after its last push ends elsewhere.
        let gone = row("branch_deletion", me, &"0".repeat(40)) + "\n" + &row("push", me, &head);
        assert_eq!(Pushers::parse(&gone, "testuser", &head), None);
        assert_eq!(Pushers::parse(&row("push", "7", &head), "testuser", &head), None);
        assert_eq!(Pushers::parse(r#"{"type":"push","actor":"x"}"#, "testuser", &head), None);
    }

    #[test]
    fn a_classic_review_setting_outside_the_known_six_is_one_admin_would_skip() {
        let prot = |reviews: &str| {
            format!(
                r#"{{"required_pull_request_reviews":{{"required_approving_review_count":1{reviews}}}}}"#
            )
        };
        let skip = |reviews: &str| Classic::parse(&prot(reviews)).unwrap().skip;
        assert_eq!(
            skip(
                r#","url":"u","dismiss_stale_reviews":true,"dismissal_restrictions":{},"require_code_owner_reviews":false,"require_last_push_approval":false"#
            ),
            None
        );
        assert_eq!(
            skip(r#","require_last_push_approval":true"#).as_deref(),
            Some("required_pull_request_reviews.require_last_push_approval")
        );
        assert_eq!(
            skip(r#","zeta":1,"bypass_pull_request_allowances":{}"#).as_deref(),
            Some("required_pull_request_reviews.bypass_pull_request_allowances")
        );
        assert_eq!(Classic::parse(&prot(r#","require_last_push_approval":"yes""#)), None);
        assert_eq!(Classic::parse(&prot(r#","require_last_push_approval":null"#)), None);
    }

    #[test]
    fn the_branch_of_a_pull_request_is_here_or_elsewhere() {
        assert_eq!(
            HeadBranch::parse(r#"{"headRefName":"feat/x","isCrossRepository":false}"#),
            Some(HeadBranch::Here("feat/x".into()))
        );
        assert_eq!(
            HeadBranch::parse(r#"{"headRefName":"feat/x","isCrossRepository":true}"#),
            Some(HeadBranch::Elsewhere)
        );
        for bad in [
            r#"{"headRefName":"","isCrossRepository":false}"#,
            r#"{"headRefName":"x","isCrossRepository":null}"#,
            r#"{"isCrossRepository":false}"#,
            "[]",
        ] {
            assert_eq!(HeadBranch::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_review_rule_parameter_outside_the_known_ten_is_one_admin_would_skip() {
        let rule = |params: &str| {
            format!(
                r#"{{"type":"pull_request","ruleset_id":9,"parameters":{{"required_approving_review_count":1{params}}}}}"#
            )
        };
        let skip = |params: &str| Rules::parse(&rule(params)).unwrap().skip;
        assert_eq!(skip(""), None);
        assert_eq!(
            skip(
                r#","dismiss_stale_reviews_on_push":true,"dismissal_restriction":{"enabled":false},"allowed_merge_methods":["merge","squash"],"required_reviewers":[],"require_last_push_approval":false"#
            ),
            None
        );
        assert_eq!(
            skip(r#","require_last_push_approval":true"#).as_deref(),
            Some("require_last_push_approval")
        );
        assert_eq!(
            skip(r#","require_extra_approval_for_unattributed_changes":true"#).as_deref(),
            Some("require_extra_approval_for_unattributed_changes")
        );
        assert_eq!(
            skip(r#","required_reviewers":[{"reviewer":{"id":3}}]"#).as_deref(),
            Some("required_reviewers")
        );
        assert_eq!(
            skip(r#","allowed_merge_methods":["merge"]"#).as_deref(),
            Some("allowed_merge_methods")
        );
        assert_eq!(skip(r#","zeta":1,"alpha":false"#).as_deref(), Some("alpha"));
        for bad in [
            r#","require_last_push_approval":"yes""#,
            r#","required_reviewers":{}"#,
            r#","allowed_merge_methods":[1]"#,
        ] {
            assert_eq!(Rules::parse(&rule(bad)), None, "{bad}");
        }
    }

    #[test]
    fn the_rules_are_read_line_by_line_and_any_bad_line_is_unreadable() {
        let rule = |id: &str, n: &str| {
            format!(
                r#"{{"type":"pull_request","ruleset_id":{id},"parameters":{{"required_approving_review_count":{n}}}}}"#
            )
        };
        let pairs = |text: &str| Rules::parse(text).map(|r| r.pairs);
        assert_eq!(pairs(""), Some(vec![]));
        assert_eq!(pairs("\n\n"), Some(vec![]));
        assert_eq!(
            pairs(&format!("{}\n{}\n", rule("9", "1"), rule("26109445", "0"))),
            Some(vec![(9, 1), (26_109_445, 0)])
        );
        for bad in [
            rule("9", "true"),
            rule("\"9\"", "1"),
            rule("9", "-1"),
            "not json".into(),
            r#"{"type":"pull_request","ruleset_id":9}"#.into(),
            r#"{"type":7}"#.into(),
            r#"["deletion"]"#.into(),
            r#"{"type":"deletion","parameters":[]}"#.into(),
            r#"{"type":"pull_request","ruleset_id":9,"parameters":{"required_approving_review_count":1,"require_code_owner_review":null}}"#.into(),
            r#"{"type":"required_status_checks","parameters":{}}"#.into(),
            r#"{"type":"required_status_checks","parameters":{"required_status_checks":[{"context":1}]}}"#.into(),
        ] {
            assert_eq!(Rules::parse(&bad), None, "{bad}");
        }
        assert_eq!(
            pairs(
                r#"{"ruleset_id":2147483647,"type":"pull_request","parameters":{"required_approving_review_count":0}}"#
            ),
            Some(vec![(2_147_483_647, 0)])
        );
        assert_eq!(
            pairs(
                r#"{"ruleset_id":2147483648,"type":"pull_request","parameters":{"required_approving_review_count":0}}"#
            ),
            None
        );
    }

    #[test]
    fn a_rule_outside_the_six_or_a_review_rule_with_threads_or_owners_is_one_admin_would_skip() {
        let skip = |text: &str| Rules::parse(text).unwrap().skip;
        assert_eq!(skip(r#"{"type":"deletion"}"#), None);
        for kind in SAFE_RULE_TYPES {
            if kind != "pull_request" && kind != "required_status_checks" {
                assert_eq!(skip(&format!(r#"{{"type":"{kind}"}}"#)), None, "{kind}");
            }
        }
        for kind in ["merge_queue", "code_scanning", "workflows", "update", "required_signatures"] {
            assert_eq!(skip(&format!(r#"{{"type":"{kind}"}}"#)), Some(kind.to_string()), "{kind}");
        }
        assert_eq!(
            skip(
                r#"{"type":"pull_request","ruleset_id":9,"parameters":{"required_approving_review_count":1,"required_review_thread_resolution":true,"require_code_owner_review":true}}"#
            ),
            Some("required_review_thread_resolution".into())
        );
        assert_eq!(
            skip(
                r#"{"type":"pull_request","ruleset_id":9,"parameters":{"required_approving_review_count":1,"required_review_thread_resolution":false,"require_code_owner_review":true}}"#
            ),
            Some("require_code_owner_review".into())
        );
        // The first in the order the rules came, and a type name prints with its control
        // characters written out.
        assert_eq!(
            skip(
                "{\"type\":\"deletion\"}\n{\"type\":\"new\\u001b[2Jkind\"}\n{\"type\":\"merge_queue\"}"
            ),
            Some("new\\x1b[2Jkind".into())
        );
        let checks = Rules::parse(
            r#"{"type":"required_status_checks","parameters":{"required_status_checks":[{"context":"rust","integration_id":15368},{"context":"docs"}]}}"#,
        )
        .unwrap()
        .checks;
        assert_eq!(checks, vec![check("rust", Some(15368)), check("docs", None)]);
    }

    #[test]
    fn the_base_takes_the_larger_count_and_lists_each_check_once() {
        let base = BaseRules {
            base: "main".into(),
            classic: Classic {
                count: 1,
                enforce: Some(false),
                skip: None,
                checks: vec![check("ci", Some(1))],
            },
            rules: Rules {
                pairs: vec![(9, 2), (10, 0)],
                skip: Some("merge_queue".into()),
                checks: vec![check("ci", Some(1)), check("ci", None), check("lint", None)],
            },
        };
        assert_eq!(base.rules_count(), 2);
        assert_eq!(base.required(), 2);
        assert_eq!(base.skip(), Some(Skip { name: "merge_queue".into(), found_in: "rules" }));
        assert_eq!(
            base.checks(),
            vec![check("ci", Some(1)), check("ci", None), check("lint", None)]
        );
        let classic_first = BaseRules {
            classic: Classic {
                skip: Some("require_code_owner_reviews".into()),
                ..base.classic.clone()
            },
            ..base
        };
        assert_eq!(
            classic_first.skip(),
            Some(Skip { name: "require_code_owner_reviews".into(), found_in: "branch protection" })
        );
    }

    #[test]
    fn a_required_check_passes_only_when_every_run_of_it_and_every_status_passed() {
        let run = |name: &str, status: &str, conclusion: &str, app: &str| {
            format!(
                r#"{{"name":"{name}","status":"{status}","conclusion":{conclusion},"app_id":{app}}}"#
            )
        };
        let ci = [check("ci", Some(15368))];
        let any = [check("ci", None)];
        let ok = run("ci", "completed", r#""success""#, "15368");
        assert_eq!(judge(&ci, &ok, ""), Ok(Verdict::Passed));
        for c in ["neutral", "skipped"] {
            let r = run("ci", "completed", &format!(r#""{c}""#), "15368");
            assert_eq!(judge(&ci, &r, ""), Ok(Verdict::Passed), "{c}");
        }
        assert_eq!(judge(&ci, "", ""), Ok(Verdict::Missing("ci".into())));
        // The app a check is bound to is the only one that counts, and a status never does.
        assert_eq!(
            judge(&ci, &run("ci", "completed", r#""success""#, "99"), ""),
            Ok(Verdict::Missing("ci".into()))
        );
        assert_eq!(
            judge(&ci, &run("ci", "completed", r#""success""#, "null"), ""),
            Ok(Verdict::Missing("ci".into()))
        );
        let success = r#"{"context":"ci","state":"success"}"#;
        assert_eq!(judge(&ci, "", success), Ok(Verdict::Missing("ci".into())));
        assert_eq!(judge(&any, "", success), Ok(Verdict::Passed));
        assert_eq!(
            judge(&any, &run("ci", "completed", r#""success""#, "99"), ""),
            Ok(Verdict::Passed)
        );
        assert_eq!(
            judge(&any, "", r#"{"context":"ci","state":"pending"}"#),
            Ok(Verdict::Running("ci".into()))
        );
        assert_eq!(
            judge(&any, "", r#"{"context":"ci","state":"error"}"#),
            Ok(Verdict::Failed("ci".into(), "error".into()))
        );
        assert_eq!(
            judge(&ci, &run("ci", "in_progress", "null", "15368"), ""),
            Ok(Verdict::Running("ci".into()))
        );
        assert_eq!(
            judge(&ci, &format!("{ok}\n{}", run("ci", "completed", r#""failure""#, "15368")), ""),
            Ok(Verdict::Failed("ci".into(), "failure".into()))
        );
        for empty in ["null", r#""""#] {
            assert_eq!(
                judge(&ci, &run("ci", "completed", empty, "15368"), ""),
                Ok(Verdict::Failed("ci".into(), "null".into())),
                "{empty}"
            );
        }
        // The first check that is not a pass, in the order they are wanted.
        let two = [check("ci", Some(15368)), check("lint", None)];
        assert_eq!(judge(&two, &ok, ""), Ok(Verdict::Missing("lint".into())));
        let tab = [check("a\tb", None)];
        assert_eq!(judge(&tab, "", ""), Ok(Verdict::Missing("a\\x09b".into())));
    }

    #[test]
    fn an_answer_that_does_not_parse_is_named_runs_first() {
        let ci = [check("ci", None)];
        for bad in [
            "x",
            r#"{"name":"ci","status":"completed","conclusion":"success"}"#,
            r#"{"name":"ci","status":"completed","conclusion":1,"app_id":null}"#,
            r#"{"name":"ci","status":"completed","conclusion":"success","app_id":"1"}"#,
        ] {
            assert_eq!(judge(&ci, bad, "x"), Err(Unparsed::CheckRuns), "{bad}");
        }
        for bad in ["x", r#"{"context":"ci"}"#, r#"{"context":"ci","state":null}"#, "[]"] {
            assert_eq!(judge(&ci, "", bad), Err(Unparsed::Statuses), "{bad}");
        }
    }

    #[test]
    fn clean_writes_every_control_character_out() {
        assert_eq!(clean("ok name"), "ok name");
        assert_eq!(clean("a\nb\u{7f}c\u{85}d\u{1b}"), "a\\x0ab\\x7fc\\x85d\\x1b");
        assert_eq!(clean("é\u{a0}"), "é\u{a0}");
    }

    #[test]
    fn a_ruleset_exempts_the_admin_role_by_id_5_or_accounts_by_their_id() {
        assert_eq!(
            Bypassers::parse(
                r#"[{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"pull_request"}]"#
            ),
            Some(Bypassers::AdminRole)
        );
        assert_eq!(
            Bypassers::parse(
                r#"[{"actor_id":4,"actor_type":"RepositoryRole"},{"actor_id":17,"actor_type":"Team"},{"actor_id":4242,"actor_type":"User"},{"actor_id":null,"actor_type":"OrganizationAdmin"}]"#
            ),
            Some(Bypassers::Users(vec!["4242".into()]))
        );
        assert_eq!(Bypassers::parse("[]"), Some(Bypassers::Users(vec![])));
        assert_eq!(
            Bypassers::parse(r#"[{"actor_id":"5","actor_type":"RepositoryRole"}]"#),
            Some(Bypassers::Users(vec![]))
        );
        for bad in ["null", "{}", r#"[{"actor_id":5}]"#, r#"[{"actor_type":5}]"#, "[5]", ""] {
            assert_eq!(Bypassers::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn lines_break_where_python_breaks_them_and_blank_ones_are_skipped() {
        assert_eq!(
            python_lines("a\nb\r\nc\rd\u{2028}e\u{85}f\n\n \t\n\u{1f}\n"),
            ["a", "b", "c", "d", "e", "f"]
        );
        assert!(python_lines("").is_empty());
        assert!(python_lines("\n\r\n").is_empty());
        // A review whose body holds U+2028 is two lines to python3, and neither half parses.
        let split = "{\"state\":\"APPROVED\",\"body\":\"a\u{2028}b\"}";
        assert_eq!(python_lines(split).len(), 2);
    }

    #[test]
    fn an_account_id_is_whole_up_to_2_to_the_63() {
        assert_eq!(
            Bypassers::parse(r#"[{"actor_id":9223372036854775807,"actor_type":"User"}]"#),
            Some(Bypassers::Users(vec!["9223372036854775807".into()]))
        );
        for big in ["9223372036854775808", "1e3", "4242.0", "-4242", "true"] {
            let text = format!(r#"[{{"actor_id":{big},"actor_type":"User"}}]"#);
            assert_eq!(Bypassers::parse(&text), Some(Bypassers::Users(vec![])), "{big}");
        }
    }

    #[test]
    fn only_path_b_merges_with_the_admin_bypass() {
        assert_eq!(Route::Review.bypass(), Bypass::NotUsed);
        assert_eq!(Route::NoneRequired { base: "main".into() }.bypass(), Bypass::NotUsed);
        assert_eq!(
            Route::AdminBypass { base: "main".into(), required: 1, checks: vec![] }.bypass(),
            Bypass::Admin
        );
        assert!(!Route::Review.is_own());
        assert!(Route::NoneRequired { base: "main".into() }.is_own());
    }
}
