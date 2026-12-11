//! Known-answer cases: the two forms a case can take, and the rules every reader shares.
//!
//! A case is `{name, inputs, expect}`: the instrument must answer, and its readings must match
//! `expect`. Or it is `{name, inputs, expect_refusal}`: the instrument must refuse these inputs,
//! and its own error must contain the text `expect_refusal` names ("x must be zero or positive").
//! A refusal case passes only when the instrument itself wrote that error; a crash, a timeout or a
//! missing result never passes one.
//!
//! Refusal cases test the limits an instrument states (degenerate geometry, impossible inputs).
//! They cannot stand in for answers: an instrument needs at least one case with readings, so a
//! program that refuses everything is never admitted.
//!
//! The kernel's `admit`, the registry's package rules ([`crate::manifest::check`]) and the diff
//! that flags loosened checks ([`crate::diff`]) all read cases through this module. Kernels up to
//! and including 0.2.3 do not know `expect_refusal`: they refuse such a manifest with "selftest
//! case … has no expect".

use crate::{Refusal, Result};
use serde_json::Value;

/// The key of a refusal case.
pub const EXPECT_REFUSAL: &str = "expect_refusal";

/// The shortest refusal text a case may expect, in characters: long enough that it names the
/// reason, not one letter any error contains.
pub const REFUSAL_TEXT_MIN: usize = 8;

/// The refusal text a case expects, when it is a refusal case.
pub fn expected_refusal(case: &Value) -> Option<&str> {
    case.get(EXPECT_REFUSAL).and_then(Value::as_str)
}

/// True for a case with readings to check (a non-empty `expect`).
pub fn has_readings(case: &Value) -> bool {
    case["expect"].as_object().is_some_and(|e| !e.is_empty())
}

/// The shape of every case, and the rule that at least one has readings. `label(k, case)` says how
/// a refusal names case k (the kernel uses the case's name, the registry its number).
pub fn check(cases: &[Value], label: &dyn Fn(usize, &Value) -> String) -> Result<()> {
    for (k, case) in cases.iter().enumerate() {
        let at = label(k, case);
        // A key this code does not know, beginning with "expect": a newer form of case.
        if let Some(key) = case.as_object().into_iter().flatten().map(|(k, _)| k.as_str()).find(|k| k.starts_with("expect") && *k != "expect" && *k != EXPECT_REFUSAL) {
            return Err(Refusal::new(format!("{at} uses \"{key}\", a kind of known answer this version of Invntr does not know"))
                .hint("it knows \"expect\" (readings) and \"expect_refusal\" (a refusal); a newer Invntr may know this one"));
        }
        match case.get(EXPECT_REFUSAL) {
            None => {
                if !has_readings(case) {
                    return Err(Refusal::new(format!("{at} has no expect"))
                        .hint("a case that only checks the program exits proves nothing: give expected readings with tolerances, or \"expect_refusal\" with the reason the instrument must give"));
                }
            }
            Some(v) => {
                let text = v.as_str().unwrap_or("");
                if text.trim().chars().count() < REFUSAL_TEXT_MIN {
                    return Err(Refusal::new(format!("{at}: expect_refusal must be text of at least {REFUSAL_TEXT_MIN} characters"))
                        .hint("write the part of the instrument's error that names the reason, such as \"x must be zero or positive\""));
                }
                if case.get("expect").is_some_and(|e| !e.is_null()) {
                    return Err(Refusal::new(format!("{at} has both expect and expect_refusal"))
                        .hint("a case either expects readings or expects a refusal; make two cases"));
                }
            }
        }
    }
    if !cases.is_empty() && !cases.iter().any(has_readings) {
        return Err(Refusal::new("every known-answer case expects a refusal; none checks a reading")
            .hint("an instrument needs at least one case with readings from a source you can cite; refusal cases only show where it says no"));
    }
    Ok(())
}

/// What one run of a refusal case did, graded: `(pass, check)`. It passes when the run failed
/// with an error the instrument wrote itself (`error_source` is `"instrument"`) that contains the
/// expected text. `rec` is the run's journal record.
pub fn grade_refusal(expected: &str, rec: &Value) -> (bool, Value) {
    let status = rec["status"].as_str().unwrap_or("");
    let error = rec["error"].as_str().unwrap_or("");
    let by_instrument = rec["error_source"] == "instrument";
    let pass = status == "failed" && by_instrument && error.contains(expected);
    let why = if pass {
        "refused, with the expected reason"
    } else if status == "ok" {
        "the instrument answered instead of refusing"
    } else if status == "failed" && !by_instrument {
        "the run failed, but not by the instrument's own refusal (a crash, a timeout or no result)"
    } else if status == "failed" {
        "refused, but its error does not contain the expected text"
    } else {
        "the run did not reach the instrument"
    };
    let check = serde_json::json!({"expect_refusal": expected, "got": {"status": status, "error": rec["error"]}, "pass": pass, "why": why});
    (pass, check)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn label(k: usize, _: &Value) -> String {
        format!("selftest case {}", k + 1)
    }

    fn reading() -> Value {
        json!({"name": "root of 4", "inputs": {"x": 4}, "expect": {"y": {"value": 2.0}}})
    }

    fn refusal(text: &str) -> Value {
        json!({"name": "no real root", "inputs": {"x": -1}, "expect_refusal": text})
    }

    #[test]
    fn a_refusal_case_beside_a_reading_case_is_accepted() {
        assert!(check(&[reading(), refusal("x must be zero or positive")], &label).is_ok());
        assert!(check(&[reading()], &label).is_ok());
    }

    #[test]
    fn refusal_cases_alone_are_refused() {
        let e = check(&[refusal("x must be zero or positive")], &label).unwrap_err();
        assert!(e.error.contains("none checks a reading"), "{e}");
    }

    #[test]
    fn a_refusal_case_must_name_its_reason_and_not_also_expect_readings() {
        let e = check(&[reading(), refusal("bad")], &label).unwrap_err();
        assert!(e.error.contains("at least 8 characters"), "{e}");
        let mut both = refusal("x must be zero or positive");
        both["expect"] = json!({"y": {"value": 1.0}});
        assert!(check(&[reading(), both], &label).unwrap_err().error.contains("both expect and expect_refusal"));
        let e = check(&[reading(), json!({"name": "n", "inputs": {}, "expect_refusal": 3})], &label).unwrap_err();
        assert!(e.error.contains("must be text"), "{e}");
    }

    #[test]
    fn a_case_without_either_form_and_an_unknown_form_are_refused() {
        let e = check(&[reading(), json!({"name": "n", "inputs": {}})], &label).unwrap_err();
        assert!(e.error.contains("selftest case 2 has no expect"), "{e}");
        let e = check(&[reading(), json!({"name": "n", "inputs": {}, "expect_warning": "x"})], &label).unwrap_err();
        assert!(e.error.contains("\"expect_warning\"") && e.error.contains("does not know"), "{e}");
    }

    #[test]
    fn only_the_instruments_own_error_with_the_text_passes() {
        let own = json!({"status": "failed", "error": "x must be zero or positive, got -1", "error_source": "instrument"});
        assert!(grade_refusal("x must be zero or positive", &own).0);
        assert!(!grade_refusal("x must be below 10", &own).0, "another reason");
        let crash = json!({"status": "failed", "error": "exited with 1 without writing result.json; x must be zero or positive"});
        assert!(!grade_refusal("x must be zero or positive", &crash).0, "a crash never passes, whatever its text");
        let answered = json!({"status": "ok", "values": {"y": 1.0}});
        let (pass, c) = grade_refusal("x must be zero or positive", &answered);
        assert!(!pass && c["why"].as_str().unwrap().contains("answered"));
        assert!(!grade_refusal("x must be zero or positive", &json!({"status": "invalid", "error": "x must be zero or positive"})).0);
    }
}
