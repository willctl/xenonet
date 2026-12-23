//! How long the work nobody is watching may go on: every headless run
//! XenoNet starts (a start, an intent's or a delegation's, one another
//! machine or an actor asked for, a turn it resumes, a run in a cell) has a
//! time limit and a step limit from its start.
//!
//! - Reaching one ends the run, mid-command if need be, and for good: a
//!   session whose run a limit ended, or that was stopped, is resumed for no
//!   sender but the person (`for_good`).
//! - Only the person changes them (`xenonet runs limits`), for the runs that
//!   start after. A run is never given more.
//! - Limits that can't be read start nothing: running without them, or with a
//!   guess, would be the one case nobody meant.
//!
//! A step is one answer of the model, as the app counts it or as its output
//! shows it (`xenonet_adapter::delivery::StepWays`). It isn't called a turn
//! here, which in XenoNet is a prompt and all that follows from it.

use serde_json::{json, Value};

/// The setting they are kept in, which leaves the store's schema as it is.
pub const SETTING: &str = "run-limits";
/// How each recent run was bounded and what ended it, by its id.
pub const RUNS_SETTING: &str = "run-ends";
/// A session a limit or a stop ended is kept under this and its id.
pub const FOR_GOOD: &str = "run-for-good:";

/// The most either may be set to: a day, and more steps than a day holds.
pub const MINUTES_MAX: u32 = 24 * 60;
pub const STEPS_MAX: u32 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub minutes: u32,
    pub steps: u32,
}

/// Until the person says otherwise: the half hour a turn has always had, and
/// more steps than a piece of work that is getting anywhere takes in it.
impl Default for Limits {
    fn default() -> Self {
        Limits { minutes: 30, steps: 200 }
    }
}

impl Limits {
    pub fn ms(&self) -> f64 {
        f64::from(self.minutes) * 60e3
    }

    pub fn json(&self) -> Value {
        json!({ "minutes": self.minutes, "steps": self.steps })
    }
}

/// One limit of `v`, a whole number in its range.
fn one(v: &Value, name: &str, max: u32) -> Result<u32, String> {
    v[name].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| (1..=max).contains(n)).ok_or_else(|| format!("{name} is a whole number from 1 to {max}"))
}

/// The limits as they are kept: the defaults when the person set none, and an
/// error for anything that isn't the two of them, whole and in range.
pub fn read(kept: &Value) -> Result<Limits, String> {
    if kept.is_null() {
        return Ok(Limits::default());
    }
    Ok(Limits { minutes: one(kept, "minutes", MINUTES_MAX)?, steps: one(kept, "steps", STEPS_MAX)? })
}

/// What a start says when the limits can't be read.
pub fn unreadable(why: &str) -> String {
    format!("the limits on runs can't be read ({why}), and XenoNet starts nothing without them: set them with xenonet runs limits set --minutes 30 --steps 200")
}

/// The limits as the person asked for them, over the ones in place: either or
/// both, and nothing else.
pub fn change(now: Limits, asked: &Value) -> Result<Limits, String> {
    let given = |k: &str| asked.get(k).is_some_and(|v| !v.is_null());
    if !given("minutes") && !given("steps") {
        return Err("say minutes, steps or both".into());
    }
    Ok(Limits {
        minutes: if given("minutes") { one(asked, "minutes", MINUTES_MAX)? } else { now.minutes },
        steps: if given("steps") { one(asked, "steps", STEPS_MAX)? } else { now.steps },
    })
}

/// What ended a run before it ended by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Time,
    Steps,
    /// It was stopped: by the person, by the intent it worked being cancelled
    /// or running out of time, or because what holds it couldn't be kept.
    Stopped,
    /// The person stopped everything.
    StoppedAll,
}

impl Ended {
    pub const ALL: [Ended; 4] = [Ended::Time, Ended::Steps, Ended::Stopped, Ended::StoppedAll];

    pub fn as_str(self) -> &'static str {
        match self {
            Ended::Time => "time",
            Ended::Steps => "steps",
            Ended::Stopped => "stopped",
            Ended::StoppedAll => "stopped-all",
        }
    }

    pub fn of(word: &str) -> Option<Ended> {
        Self::ALL.into_iter().find(|e| e.as_str() == word)
    }

    /// Why the run ended, for whoever asked for it and for its record.
    pub fn words(self, limits: Limits) -> String {
        match self {
            Ended::Time => format!("it reached its time limit ({} minutes), so it was ended", limits.minutes),
            Ended::Steps => format!("it reached its step limit ({} steps), so it was ended", limits.steps),
            Ended::Stopped => "it was stopped".into(),
            Ended::StoppedAll => "it was stopped, with everything that ran unattended here".into(),
        }
    }
}

/// Why a session whose run ended this way isn't resumed for a sender.
pub fn for_good(kept: &Value) -> String {
    let why = kept["ended"].as_str().and_then(Ended::of).map_or("was ended", |e| match e {
        Ended::Time => "reached its time limit",
        Ended::Steps => "reached its step limit",
        Ended::Stopped | Ended::StoppedAll => "was stopped",
    });
    format!("its last run {why}, which ends it for good: only your own message starts another turn of it")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_nobody_set_are_the_defaults_and_ones_that_cant_be_read_are_an_error_never_a_guess() {
        assert_eq!(read(&Value::Null), Ok(Limits { minutes: 30, steps: 200 }));
        assert_eq!(read(&json!({ "minutes": 10, "steps": 40 })), Ok(Limits { minutes: 10, steps: 40 }));
        for bad in [
            json!({}),
            json!({ "minutes": 10 }),
            json!({ "steps": 10 }),
            json!({ "minutes": 0, "steps": 40 }),
            json!({ "minutes": 10, "steps": 0 }),
            json!({ "minutes": -1, "steps": 40 }),
            json!({ "minutes": 10.5, "steps": 40 }),
            json!({ "minutes": "10", "steps": 40 }),
            json!({ "minutes": MINUTES_MAX + 1, "steps": 40 }),
            json!({ "minutes": 10, "steps": u64::MAX }),
            json!([10, 40]),
            json!("none"),
            json!(false),
        ] {
            let why = read(&bad).expect_err(&bad.to_string());
            assert!(unreadable(&why).contains("starts nothing"), "{bad}");
        }
    }

    #[test]
    fn the_person_changes_one_or_both_within_range_and_nothing_else_is_a_change() {
        let now = Limits::default();
        assert_eq!(change(now, &json!({ "minutes": 90 })), Ok(Limits { minutes: 90, steps: 200 }));
        assert_eq!(change(now, &json!({ "steps": 20, "minutes": null })), Ok(Limits { minutes: 30, steps: 20 }));
        for bad in [json!({}), json!({ "hours": 2 }), json!({ "minutes": 0 }), json!({ "minutes": 1441 }), json!({ "steps": "all" }), Value::Null] {
            assert!(change(now, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn each_end_has_a_word_that_is_read_back_and_says_which_limit() {
        let l = Limits { minutes: 7, steps: 9 };
        for e in Ended::ALL {
            assert_eq!(Ended::of(e.as_str()), Some(e));
        }
        assert_eq!(Ended::of("done"), None);
        assert!(Ended::Time.words(l).contains("time limit (7 minutes)") && Ended::Steps.words(l).contains("step limit (9 steps)"));
        assert!(for_good(&json!({ "ended": "steps" })).contains("reached its step limit") && for_good(&json!(7)).contains("only your own message"));
    }
}
