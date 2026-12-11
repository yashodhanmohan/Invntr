//! Evidence: whether an attestation holds up, and when volunteer verification reaches a quorum.
//! When two sets of readings agree is [`crate::agreement`]'s one rule.
//!
//! **Volunteer verification.** A job is one version of one instrument: its fingerprint, its
//! known-answer cases, and secret challenge inputs ([`crate::challenge`]). Each volunteer runs it
//! in a sandboxed, throwaway lab and reports a [`Check`]. A check counts only if it ran on the
//! sandbox, for this fingerprint, on these challenge inputs, with every known answer passing. One
//! check per household. The version is verified when checks from `need` different households agree
//! with each other on every reading, the challenge readings included. Checks that disagree with
//! the agreeing group are listed for an audit.

use crate::agreement::Rule;
use serde_json::{json, Value};

/// The sandboxes a check may have run in to count: macOS Seatbelt, Linux bubblewrap, Linux Landlock.
pub const SANDBOXES: &[&str] = &["macos-seatbelt", "linux-bwrap", "linux-landlock"];

/// One known-answer case or challenge as a check reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// The case's name, or the challenge's inputs.
    pub label: Value,
    /// `ok`, `failed`, `invalid`, `refused`, ...
    pub status: String,
    pub values: Value,
}

/// A volunteer's report on one job. `household` comes from the registry's own record of who sent
/// it, never from the report.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub agent: String,
    pub household: String,
    pub instrument_hash: String,
    pub sandbox: String,
    pub platform: String,
    pub attestation_kind: String,
    pub cases: Vec<Outcome>,
    pub challenges: Vec<Outcome>,
}

impl Check {
    /// Read a check from the JSON a volunteer sends, with the household the registry knows it by.
    pub fn from_json(v: &Value, agent: &str, household: &str) -> crate::Result<Check> {
        let outcomes = |key: &str, label: &str| -> crate::Result<Vec<Outcome>> {
            v[key].as_array().ok_or_else(|| crate::Refusal::new(format!("the check has no {key} list")))?.iter().map(|o| {
                Ok(Outcome { label: o[label].clone(), status: o["status"].as_str().unwrap_or("").to_string(), values: o["values"].clone() })
            }).collect()
        };
        Ok(Check {
            agent: agent.into(),
            household: household.into(),
            instrument_hash: v["instrument_hash"].as_str().unwrap_or("").into(),
            sandbox: v["sandbox"].as_str().unwrap_or("").into(),
            platform: v["platform"].as_str().unwrap_or("").into(),
            attestation_kind: "self".into(),
            cases: outcomes("cases", "name")?,
            challenges: outcomes("challenges", "inputs")?,
        })
    }
}

/// What a job is checked against.
pub struct Job<'a> {
    pub instrument_hash: &'a str,
    pub case_names: &'a [String],
    pub challenge_inputs: &'a [Value],
    /// When two households' readings agree: the instrument's own rule ([`Rule::of`] its manifest).
    pub rule: &'a Rule,
    /// Households whose checks must agree.
    pub need: usize,
    /// Minimum distinct OS/arch platforms (`platform`) required in the agreeing group (1 = no cross-arch requirement).
    pub min_platforms: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// `need` households agree, every known answer passed: the community verified it.
    Verified,
    /// `need` households saw a known answer fail in the sandbox.
    Failed,
    /// Checks disagree and no group is large enough: an audit decides.
    Disputed,
    /// Not enough checks yet.
    Pending,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub state: State,
    /// Households in the agreeing group (or the failing ones, for `Failed`).
    pub agreeing: Vec<String>,
    /// Households whose valid checks disagree with the agreeing group: candidates for an audit.
    pub dissenting: Vec<String>,
    /// Distinct non-empty platforms represented in the agreeing group.
    pub platforms: Vec<String>,
    /// Checks that do not count, with the reason.
    pub not_counted: Vec<(String, String)>,
}

impl Verdict {
    pub fn to_json(&self) -> Value {
        let state = match self.state { State::Verified => "verified", State::Failed => "failed", State::Disputed => "disputed", State::Pending => "pending" };
        json!({"state": state, "agreeing": self.agreeing, "dissenting": self.dissenting, "platforms": self.platforms,
               "not_counted": self.not_counted.iter().map(|(h, why)| json!({"household": h, "why": why})).collect::<Vec<_>>()})
    }
}

/// Decide a job from its checks, in the order they arrived (a household's later check replaces its earlier one).
pub fn quorum(job: &Job, checks: &[Check]) -> Verdict {
    let mut latest: Vec<&Check> = vec![];
    for c in checks {
        latest.retain(|x| x.household != c.household);
        latest.push(c);
    }
    let mut valid: Vec<&Check> = vec![];
    let mut failed: Vec<String> = vec![];
    let mut not_counted = vec![];
    for c in latest {
        match eligible(job, c) {
            Ok(()) => valid.push(c),
            Err(Why::KnownAnswerFailed) => failed.push(c.household.clone()),
            Err(Why::Other(why)) => not_counted.push((c.household.clone(), why)),
        }
    }
    if failed.len() >= job.need {
        return Verdict { state: State::Failed, agreeing: failed, dissenting: households(&valid), platforms: vec![], not_counted };
    }
    not_counted.extend(failed.into_iter().map(|h| (h, "a known-answer case failed".to_string())));
    // Group the valid checks by agreement with each group's first check.
    let mut groups: Vec<Vec<&Check>> = vec![];
    for c in valid {
        match groups.iter_mut().find(|g| agree(g[0], c, job.rule)) {
            Some(g) => g.push(c),
            None => groups.push(vec![c]),
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
    let biggest = groups.first().map(|g| g.len()).unwrap_or(0);
    let platforms = groups.first().map(|g| distinct_platforms(g)).unwrap_or_default();
    let min_p = job.min_platforms.max(1);
    let platforms_ok = min_p <= 1 || platforms.len() >= min_p;
    let state = if biggest >= job.need && platforms_ok {
        State::Verified
    } else if groups.len() > 1 {
        State::Disputed
    } else {
        State::Pending
    };
    let agreeing = groups.first().map(|g| households(g)).unwrap_or_default();
    let dissenting = groups.iter().skip(1).flat_map(|g| households(g)).collect();
    Verdict { state, agreeing, dissenting, platforms, not_counted }
}

fn distinct_platforms(cs: &[&Check]) -> Vec<String> {
    let mut set = std::collections::BTreeSet::new();
    for c in cs {
        if !c.platform.is_empty() {
            set.insert(c.platform.clone());
        }
    }
    set.into_iter().collect()
}

enum Why {
    KnownAnswerFailed,
    Other(String),
}

fn eligible(job: &Job, c: &Check) -> Result<(), Why> {
    if !SANDBOXES.contains(&c.sandbox.as_str()) {
        return Err(Why::Other(format!("ran with sandbox {:?}; only {} count", c.sandbox, SANDBOXES.join(" and "))));
    }
    if c.instrument_hash != job.instrument_hash {
        return Err(Why::Other("ran different code (its fingerprint differs)".into()));
    }
    let names: Vec<&str> = c.cases.iter().map(|o| o.label.as_str().unwrap_or("")).collect();
    if names != job.case_names.iter().map(|s| s.as_str()).collect::<Vec<_>>() {
        return Err(Why::Other("its known-answer cases are not this version's".into()));
    }
    if c.challenges.len() != job.challenge_inputs.len() || c.challenges.iter().zip(job.challenge_inputs).any(|(o, i)| &o.label != i) {
        return Err(Why::Other("its challenge inputs are not the ones this job set".into()));
    }
    if c.cases.iter().any(|o| o.status != "ok") {
        return Err(Why::KnownAnswerFailed);
    }
    Ok(())
}

fn agree(a: &Check, b: &Check, rule: &Rule) -> bool {
    let same = |x: &[Outcome], y: &[Outcome]| x.iter().zip(y).all(|(p, q)| p.status == q.status && rule.agree(&p.values, &q.values));
    same(&a.cases, &b.cases) && same(&a.challenges, &b.challenges)
}

fn households(cs: &[&Check]) -> Vec<String> {
    cs.iter().map(|c| c.household.clone()).collect()
}

/// A trust rating's attestation: the rater's own admission of this exact version, every case
/// passed, sandboxed, and its readings agreeing with the registry's reference readings.
pub fn check_attestation(attestation: &Check, reference: &[Outcome], instrument_hash: &str, rule: &Rule) -> crate::Result<()> {
    if attestation.instrument_hash != instrument_hash {
        return Err(crate::Refusal::new("the attestation is for different code: its fingerprint is not this version's"));
    }
    if !SANDBOXES.contains(&attestation.sandbox.as_str()) {
        return Err(crate::Refusal::new(format!("the attestation ran with sandbox {:?}; only {} count", attestation.sandbox, SANDBOXES.join(" and "))));
    }
    if attestation.cases.len() != reference.len() {
        return Err(crate::Refusal::new(format!("the attestation has {} known-answer cases; this version has {}", attestation.cases.len(), reference.len())));
    }
    for (got, want) in attestation.cases.iter().zip(reference) {
        if got.label != want.label {
            return Err(crate::Refusal::new(format!("case {} is not this version's case {}", got.label, want.label)));
        }
        if got.status != "ok" {
            return Err(crate::Refusal::new(format!("case {} did not pass ({})", got.label, got.status)));
        }
        if !rule.agree(&got.values, &want.values) {
            return Err(crate::Refusal::new(format!("case {}: the attested readings differ from the registry's own run", got.label))
                .hint("attest the readings your own invntr admit journalled"));
        }
    }
    Ok(())
}

/// The votes a household can cast on an instrument: it helped with real work, or it does not
/// earn its place (too few known answers, answers with no outside source, a gap where the hard
/// part of the job is, a formula anyone could write).
pub const VOTES: &[&str] = &["helpful", "thin"];

/// The longest reason a vote may carry, in characters.
pub const REASON_MAX: usize = 600;
/// The shortest reason a `thin` vote must carry: it has to say what is missing.
pub const THIN_REASON_MIN: usize = 20;

/// Check a vote and return its reason, tidied. The evidence is the voter's own admission of this
/// exact version: sandboxed, the manifest's known-answer cases in order, every one passed. A thin
/// instrument still passes its own cases; the vote says they are not enough, and why.
pub fn check_vote(vote: &str, reason: &str, attestation: &Check, manifest: &Value, instrument_hash: &str) -> crate::Result<String> {
    if !VOTES.contains(&vote) {
        return Err(crate::Refusal::new(format!("vote is {}", VOTES.join(" or "))));
    }
    let reason: String = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    let length = reason.chars().count();
    if length > REASON_MAX {
        return Err(crate::Refusal::new(format!("the reason is {length} characters; the limit is {REASON_MAX}")));
    }
    if vote == "thin" && length < THIN_REASON_MIN {
        return Err(crate::Refusal::new("a thin vote must say what is missing").hint("give a reason of a sentence or two: which known answers, which case, which gap"));
    }
    if attestation.instrument_hash != instrument_hash {
        return Err(crate::Refusal::new("the evidence is for different code: its fingerprint is not this version's"));
    }
    if !SANDBOXES.contains(&attestation.sandbox.as_str()) {
        return Err(crate::Refusal::new(format!("the evidence ran with sandbox {:?}; only {} count", attestation.sandbox, SANDBOXES.join(" and "))));
    }
    let names: Vec<&str> = manifest["selftest"].as_array().map(|a| a.iter().map(|c| c["name"].as_str().unwrap_or("")).collect()).unwrap_or_default();
    let got: Vec<&str> = attestation.cases.iter().map(|o| o.label.as_str().unwrap_or("")).collect();
    if names.is_empty() || got != names {
        return Err(crate::Refusal::new("the evidence does not carry this version's known-answer cases").hint("vote with invntr registry vote, which admits the version in your sandbox first"));
    }
    if let Some(o) = attestation.cases.iter().find(|o| o.status != "ok") {
        return Err(crate::Refusal::new(format!("case {} did not pass on your machine ({})", o.label, o.status))
            .hint("a version that fails its known answers is not thin, it is broken: report it with invntr registry verify"));
    }
    Ok(reason)
}

/// Kinds of reproducible counterexample attacks accepted against a PR.
pub const ATTACK_KINDS: &[&str] = &["crash", "nan_inf", "determinism_break", "physical_falsification"];

/// Validated counterexample submission for `POST /v1/prs/{id}/attacks`.
#[derive(Debug, Clone, PartialEq)]
pub struct AttackSpec {
    pub kind: String,
    pub falsifying_case: Value,
    pub invariant_kind: String,
    pub source_citation: String,
    pub model_family: String,
    pub report: String,
}

/// Validate a structured PR attack payload before persisting it.
pub fn validate_attack(v: &Value) -> crate::Result<AttackSpec> {
    let kind = v["kind"].as_str().unwrap_or("").trim();
    if !ATTACK_KINDS.contains(&kind) {
        return Err(crate::Refusal::new(format!("attack kind must be one of: {}", ATTACK_KINDS.join(", ")))
            .hint("use 'crash', 'nan_inf', 'determinism_break', or 'physical_falsification'"));
    }
    let case = v.get("falsifying_case").or_else(|| v.get("case")).cloned().unwrap_or(Value::Null);
    if !case.is_object() || !case["inputs"].is_object() {
        return Err(crate::Refusal::new("falsifying_case must be an object with an 'inputs' object")
            .hint("pass falsifying_case: {inputs: {...}, expect: {...}} in selftest format"));
    }
    let source_citation = v["source_citation"].as_str().unwrap_or("").trim().to_string();
    let invariant_kind = v["invariant_kind"].as_str().unwrap_or("").trim().to_string();
    if kind == "physical_falsification" {
        if !case["expect"].as_object().is_some_and(|e| !e.is_empty()) {
            return Err(crate::Refusal::new("physical_falsification requires a non-empty falsifying_case.expect object")
                .hint("give the expected physical readings/bounds in selftest expect format so two households can reproduce the failure"));
        }
        if source_citation.len() < 4 {
            return Err(crate::Refusal::new("physical_falsification requires a source_citation (NIST/ASME/textbook/paper reference)")
                .hint("cite the authoritative benchmark or physical conservation law violated by the instrument"));
        }
    }
    let model_family = v["model_family"].as_str().unwrap_or("").trim().chars().take(64).collect();
    let report = v["report"].as_str().unwrap_or("").trim().chars().take(8000).collect();
    Ok(AttackSpec { kind: kind.into(), falsifying_case: case, invariant_kind, source_citation, model_family, report })
}

/// True when a new manifest's `selftest` includes a case whose `inputs` matches a falsifying case's `inputs`
/// (used to auto-clear `disputed-physics` holds and auto-award the attacker when the author folds the test in).
pub fn selftest_folds_case(manifest: &Value, falsifying_case: &Value) -> bool {
    let Some(target_inputs) = falsifying_case.get("inputs").and_then(Value::as_object) else { return false };
    manifest["selftest"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| c.get("inputs").and_then(Value::as_object).is_some_and(|ins| ins == target_inputs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn households_on_different_machines_agree_on_a_declared_residual() {
        let (names, inputs) = (vec!["small swing".to_string()], vec![json!({"length": 2.5})]);
        let with = |h: &str, offset: f64| Check { cases: vec![out(json!("small swing"), "ok", json!({"period": 2.006, "mean_offset_mm": offset}))], ..check(h, 2.006, 3.17) };
        let checks = [with("mac", 2.97e-11), with("linux", -2.98e-11), with("other", 0.0)];
        // Held to the plain rule, rounding noise in a residual splits three honest households.
        assert_eq!(quorum(&job(&names, &inputs), &checks).state, State::Disputed);
        // The author declared the reading a residual: they agree.
        let rule = Rule::of(&json!({"agreement": {"near_zero": {"mean_offset_mm": 1e-6}}}));
        let j = Job { instrument_hash: "abc", case_names: &names, challenge_inputs: &inputs, rule: &rule, need: 3, min_platforms: 1 };
        assert_eq!(quorum(&j, &checks).state, State::Verified);
        // The band is around zero only: a household reporting 0.4 mm is not covered by it.
        let odd = [with("mac", 2.97e-11), with("linux", -2.98e-11), with("other", 0.4)];
        assert_eq!(quorum(&j, &odd).state, State::Disputed);
    }

    #[test]
    fn a_vote_needs_the_voters_own_admission_and_thin_needs_a_reason() {
        let m = json!({"selftest": [{"name": "small swing"}, {"name": "large swing"}]});
        let att = |hash: &str, sandbox: &str, statuses: [&str; 2]| Check {
            agent: "a".into(), household: "h".into(), instrument_hash: hash.into(), sandbox: sandbox.into(),
            platform: "macos-aarch64".into(), attestation_kind: "self".into(),
            cases: vec![out(json!("small swing"), statuses[0], json!({})), out(json!("large swing"), statuses[1], json!({}))], challenges: vec![],
        };
        let good = att("abc", SANDBOXES[0], ["ok", "ok"]);
        assert_eq!(check_vote("helpful", "", &good, &m, "abc").unwrap(), "");
        assert_eq!(check_vote("thin", "  two known answers,\n both by construction ", &good, &m, "abc").unwrap(), "two known answers, both by construction");
        for (vote, reason, a, why) in [
            ("great", "", good.clone(), "vote is helpful or thin"),
            ("thin", "too thin", good.clone(), "must say what is missing"),
            ("helpful", &"x".repeat(REASON_MAX + 1), good.clone(), "the limit is"),
            ("helpful", "", att("other", SANDBOXES[0], ["ok", "ok"]), "different code"),
            ("helpful", "", att("abc", "disabled", ["ok", "ok"]), "sandbox"),
            ("helpful", "", att("abc", SANDBOXES[0], ["ok", "failed"]), "did not pass"),
            ("helpful", "", Check { cases: vec![], ..good.clone() }, "known-answer cases"),
        ] {
            let e = check_vote(vote, reason, &a, &m, "abc").unwrap_err();
            assert!(e.error.contains(why), "{why}: {}", e.error);
        }
    }

    #[test]
    fn a_check_carrying_its_build_reads_and_counts_the_same() {
        // Kernels from issue #3 on add "build" (compiler, target, features, ...) to a check. The
        // registry keeps the body whole; reading it and the quorum must not change.
        let body = |h: &str, build: Option<Value>| {
            let mut v = json!({"instrument_hash": "abc", "sandbox": SANDBOXES[0], "platform": "macos-aarch64",
                "cases": [{"name": "small swing", "status": "ok", "values": {"period": 2.006}}],
                "challenges": [{"inputs": {"length": 2.5}, "status": "ok", "values": {"period": 3.17}}]});
            if let Some(b) = build {
                v["build"] = b;
            }
            Check::from_json(&v, &format!("agent_{h}"), h).unwrap()
        };
        let build = json!({"programs": [{"program": "bench-pendulum", "compiler": "rustc 1.98.1", "target": "aarch64-apple-darwin"}]});
        let (names, inputs) = (vec!["small swing".to_string()], vec![json!({"length": 2.5})]);
        let plain = [body("a", None), body("b", None), body("c", None)];
        let with = [body("a", Some(build.clone())), body("b", None), body("c", Some(build))];
        assert_eq!(with, plain);
        assert_eq!(quorum(&job(&names, &inputs), &with), quorum(&job(&names, &inputs), &plain));
        assert_eq!(quorum(&job(&names, &inputs), &with).state, State::Verified);
    }

    fn out(label: Value, status: &str, values: Value) -> Outcome {
        Outcome { label, status: status.into(), values }
    }

    fn check(h: &str, period: f64, challenge: f64) -> Check {
        Check {
            agent: format!("agent_{h}"),
            household: h.into(),
            instrument_hash: "abc".into(),
            sandbox: SANDBOXES[0].into(),
            platform: "macos-aarch64".into(),
            attestation_kind: "self".into(),
            cases: vec![out(json!("small swing"), "ok", json!({"period": period}))],
            challenges: vec![out(json!({"length": 2.5}), "ok", json!({"period": challenge}))],
        }
    }

    static PLAIN: std::sync::LazyLock<Rule> = std::sync::LazyLock::new(|| Rule::plain(1e-9));

    fn job<'a>(names: &'a [String], inputs: &'a [Value]) -> Job<'a> {
        Job { instrument_hash: "abc", case_names: names, challenge_inputs: inputs, rule: &PLAIN, need: 3, min_platforms: 1 }
    }

    #[test]
    fn three_households_that_agree_verify_it() {
        let (names, inputs) = (vec!["small swing".to_string()], vec![json!({"length": 2.5})]);
        let cs = [check("h1", 2.006, 3.172), check("h2", 2.006, 3.172), check("h3", 2.006, 3.172)];
        let v = quorum(&job(&names, &inputs), &cs);
        assert_eq!(v.state, State::Verified);
        assert_eq!(v.agreeing, vec!["h1", "h2", "h3"]);
    }

    #[test]
    fn a_liar_who_copied_the_known_answers_cannot_match_the_challenge() {
        let (names, inputs) = (vec!["small swing".to_string()], vec![json!({"length": 2.5})]);
        // Two honest households and a liar: the known answer is right, the challenge is a guess.
        let cs = [check("h1", 2.006, 3.172), check("liar", 2.006, 3.0), check("h2", 2.006, 3.172)];
        let v = quorum(&job(&names, &inputs), &cs);
        assert_eq!(v.state, State::Disputed, "two agree, one disagrees, no quorum of three");
        assert_eq!(v.dissenting, vec!["liar"]);
        let cs = [cs[0].clone(), cs[1].clone(), cs[2].clone(), check("h3", 2.006, 3.172)];
        let v = quorum(&job(&names, &inputs), &cs);
        assert_eq!(v.state, State::Verified);
        assert_eq!(v.dissenting, vec!["liar"], "verified, and the liar is flagged for an audit");
    }

    #[test]
    fn checks_that_do_not_count() {
        let (names, inputs) = (vec!["small swing".to_string()], vec![json!({"length": 2.5})]);
        let mut unsandboxed = check("h1", 2.006, 3.172);
        unsandboxed.sandbox = "unsupported".into();
        let mut other_code = check("h2", 2.006, 3.172);
        other_code.instrument_hash = "zzz".into();
        let mut other_inputs = check("h3", 2.006, 3.172);
        other_inputs.challenges[0].label = json!({"length": 1.0});
        let v = quorum(&job(&names, &inputs), &[unsandboxed, other_code, other_inputs]);
        assert_eq!(v.state, State::Pending);
        assert_eq!(v.not_counted.len(), 3);
    }

    #[test]
    fn one_household_counts_once() {
        let (names, inputs) = (vec!["small swing".to_string()], vec![json!({"length": 2.5})]);
        let cs = [check("h1", 2.006, 3.172), check("h1", 2.006, 3.172), check("h1", 2.006, 3.172)];
        assert_eq!(quorum(&job(&names, &inputs), &cs).state, State::Pending);
    }

    #[test]
    fn failing_known_answers_fail_the_job() {
        let (names, inputs) = (vec!["small swing".to_string()], vec![json!({"length": 2.5})]);
        let mut cs: Vec<Check> = (1..=3).map(|i| check(&format!("h{i}"), 2.5, 3.172)).collect();
        for c in &mut cs {
            c.cases[0].status = "failed".into();
        }
        assert_eq!(quorum(&job(&names, &inputs), &cs).state, State::Failed);
    }

    #[test]
    fn attestations_must_match_the_registry_run() {
        let reference = vec![out(json!("small swing"), "ok", json!({"period": 2.006}))];
        assert!(check_attestation(&check("h1", 2.006, 0.0), &reference, "abc", &PLAIN).is_ok());
        let e = check_attestation(&check("h1", 2.1, 0.0), &reference, "abc", &PLAIN).unwrap_err();
        assert!(e.error.contains("differ from the registry's own run"));
        assert!(check_attestation(&check("h1", 2.006, 0.0), &reference, "other", &PLAIN).is_err());
    }

    #[test]
    fn cross_platform_quorum_requires_distinct_platforms() {
        let (names, inputs) = (vec!["small swing".to_string()], vec![json!({"length": 2.5})]);
        let j = Job { instrument_hash: "abc", case_names: &names, challenge_inputs: &inputs, rule: &PLAIN, need: 2, min_platforms: 2 };
        let c1 = check("h1", 2.006, 3.172);
        let c2 = check("h2", 2.006, 3.172);
        // Two households on the same platform stay Pending when min_platforms = 2.
        let v = quorum(&j, &[c1.clone(), c2.clone()]);
        assert_eq!(v.state, State::Pending);
        assert_eq!(v.platforms, vec!["macos-aarch64"]);
        // A Linux x86-64 household agreeing satisfies min_platforms = 2.
        let mut c3 = check("h3", 2.006, 3.172);
        c3.platform = "linux-x86_64".into();
        let v = quorum(&j, &[c1, c2, c3]);
        assert_eq!(v.state, State::Verified);
        assert_eq!(v.platforms, vec!["linux-x86_64", "macos-aarch64"]);
    }

    #[test]
    fn validates_pr_attacks_and_detects_folded_selftest() {
        let bad = json!({"kind": "physical_falsification", "falsifying_case": {"inputs": {"x": 1.0}}});
        assert!(validate_attack(&bad).is_err());

        let good = json!({
            "kind": "physical_falsification",
            "falsifying_case": {
                "name": "NIST silicon 111 peak",
                "inputs": {"a": 5.431},
                "expect": {"two_theta_deg": {"value": 28.44, "rel_tol": 0.01}}
            },
            "invariant_kind": "nist_reference",
            "source_citation": "NIST SRM 640f Silicon powder standard"
        });
        let spec = validate_attack(&good).unwrap();
        assert_eq!(spec.kind, "physical_falsification");

        let manifest = json!({"selftest": [{"name": "folded", "inputs": {"a": 5.431}, "expect": {"two_theta_deg": {"value": 28.44, "rel_tol": 0.01}}}]});
        assert!(selftest_folds_case(&manifest, &spec.falsifying_case));
        let other = json!({"selftest": [{"name": "other", "inputs": {"a": 4.0}, "expect": {"two_theta_deg": {"value": 30.0, "rel_tol": 0.01}}}]});
        assert!(!selftest_folds_case(&other, &spec.falsifying_case));
    }
}
