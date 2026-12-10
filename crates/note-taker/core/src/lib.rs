//! The domain and use cases of the `note-taker` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `note-taker-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use note_taker_contract::{
    AgentState, Availability, BatchReport, PauseReason, ReportStatus, Writes,
};

/// The text that starts a batch. The system prompt of the agent explains it.
pub const BATCH_PROMPT: &str = "New turns are waiting. Handle them.";

/// When to start a batch. The agent costs money for each call, so the policy
/// waits for the user to stop speaking, and does not wait for ever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchPolicy {
    /// How long no new turn must arrive before a batch starts, in milliseconds.
    pub quiet_ms: u64,
    /// The longest a waiting turn waits, in milliseconds.
    pub longest_wait_ms: u64,
}

impl Default for BatchPolicy {
    fn default() -> Self {
        Self {
            quiet_ms: 4_000,
            longest_wait_ms: 30_000,
        }
    }
}

impl BatchPolicy {
    /// Tell if a batch starts now. `waiting` is the number of turns after the
    /// cursor. The times count from the last new turn and from the oldest waiting turn.
    #[must_use]
    pub const fn due(&self, waiting: u64, since_last_turn_ms: u64, since_oldest_ms: u64) -> bool {
        waiting > 0
            && (since_last_turn_ms >= self.quiet_ms || since_oldest_ms >= self.longest_wait_ms)
    }
}

/// When to start the agent again with an empty context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestartPolicy {
    /// The most batches in one run.
    pub max_batches: u32,
    /// The most tokens in one run.
    pub token_budget: u64,
    /// The longest life of one run, in milliseconds.
    pub max_age_ms: u64,
}

impl Default for RestartPolicy {
    // Measured: the fixed prefix is 4.2k tokens, and each batch adds 2k to 3k.
    // Old batches are useless (the notes are in the database), but each new
    // batch pays to read them, so a short run is cheaper than a long one.
    fn default() -> Self {
        Self {
            max_batches: 10,
            token_budget: 20_000,
            max_age_ms: 30 * 60 * 1_000,
        }
    }
}

impl RestartPolicy {
    /// Tell if the run has lived long enough.
    #[must_use]
    pub const fn restart(&self, batches: u32, tokens: u64, age_ms: u64) -> bool {
        batches >= self.max_batches || tokens >= self.token_budget || age_ms >= self.max_age_ms
    }
}

const BACKOFF_FIRST_MS: u64 = 2_000;
const BACKOFF_LONGEST_MS: u64 = 5 * 60 * 1_000;

/// How long to wait after `failures` failures in a row: 2 s, 4 s, 8 s and so on, up to 5 minutes.
#[must_use]
pub fn backoff_ms(failures: u32) -> u64 {
    let doubled = BACKOFF_FIRST_MS.saturating_mul(
        1_u64
            .checked_shl(failures.saturating_sub(1))
            .unwrap_or(u64::MAX),
    );
    if failures == 0 {
        0
    } else {
        doubled.min(BACKOFF_LONGEST_MS)
    }
}

/// Why the service refused a turn, when Claude Code returns the refusal as
/// the answer text instead of an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The account used up its plan limit or its credit.
    Quota,
    /// The service is busy or limits the rate.
    RateLimit,
    /// The context of the run is too large for the model.
    Overflow,
    /// The login is missing or expired.
    Auth,
}

/// The longest answer that can be a refusal. A refusal is one short line,
/// so a long answer that only uses the same words is never one.
const REFUSAL_LONGEST: usize = 300;

/// The start of each refusal text of Claude Code 2.1, a word that the text
/// must hold too, and its class. The order matters: an `API Error` line about
/// the prompt size is an overflow.
const REFUSALS: [(&str, &str, Refusal); 13] = [
    ("prompt is too long", "", Refusal::Overflow),
    ("api error: 400", "prompt is too long", Refusal::Overflow),
    ("you've hit your", "limit", Refusal::Quota),
    ("claude ai usage limit reached", "", Refusal::Quota),
    ("5-hour limit reached", "", Refusal::Quota),
    ("weekly limit reached", "", Refusal::Quota),
    ("credit balance is too low", "", Refusal::Quota),
    ("api error: 429", "", Refusal::RateLimit),
    ("api error: 529", "", Refusal::RateLimit),
    ("not logged in", "", Refusal::Auth),
    ("invalid api key", "", Refusal::Auth),
    ("oauth token", "", Refusal::Auth),
    ("api error: 401", "", Refusal::Auth),
];

/// Find out if the answer of a turn is a refusal of the service.
///
/// The whole answer must be the refusal: it is short, and it starts with a
/// known text. Prose that only uses the same words is no refusal.
#[must_use]
pub fn refusal(answer: &str) -> Option<Refusal> {
    let text = answer.trim();
    if text.chars().count() > REFUSAL_LONGEST {
        return None;
    }
    let lower = text.to_lowercase();
    REFUSALS
        .iter()
        .find(|(start, word, _)| lower.starts_with(start) && lower.contains(word))
        .map(|(_, _, class)| *class)
}

/// The switch in the menu, with the consent of the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Switch {
    enabled: bool,
    consented: bool,
}

/// What the app does after the user clicks the switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// Show the terms. The agent does not start until the user agrees.
    AskConsent,
    /// Start the agent.
    TurnOn,
    /// Stop the agent.
    TurnOff,
}

impl Switch {
    /// A switch from the saved state.
    #[must_use]
    pub const fn new(enabled: bool, consented: bool) -> Self {
        Self {
            enabled: enabled && consented,
            consented,
        }
    }

    /// The user clicks the switch.
    pub const fn click(&mut self) -> Click {
        if self.enabled {
            self.enabled = false;
            Click::TurnOff
        } else if self.consented {
            self.enabled = true;
            Click::TurnOn
        } else {
            Click::AskConsent
        }
    }

    /// The user agrees to the terms.
    pub const fn agree(&mut self) {
        self.consented = true;
        self.enabled = true;
    }

    /// Whether the agent should run now.
    #[must_use]
    pub const fn enabled(self) -> bool {
        self.enabled
    }

    /// Whether the user agreed to the terms.
    #[must_use]
    pub const fn consented(self) -> bool {
        self.consented
    }
}

/// What the menu shows.
#[must_use]
pub fn state(
    switch: Switch,
    availability: Availability,
    pause: Option<&PauseReason>,
) -> AgentState {
    if !switch.enabled() {
        return AgentState::Off;
    }
    match (availability, pause) {
        (Availability::NotInstalled, _) => AgentState::NotInstalled,
        (Availability::NotLoggedIn, _) => AgentState::NotLoggedIn,
        (Availability::Ready, Some(reason)) => AgentState::Paused {
            reason: reason.clone(),
        },
        (Availability::Ready, None) => AgentState::Running,
    }
}

/// Check the report of a batch against the turns that the app sent, from
/// `first` to `last`, and against how its writes ended.
///
/// A batch whose writes were all refused is not done, even if the agent says
/// so: the turns stay in the queue for the next try.
///
/// The agent can read fewer turns than the app sent, so the report can end
/// before `last`. It must start at `first` or before, and it must reach
/// `first`, so that the cursor moves. Returns the `seq` to acknowledge.
///
/// # Errors
///
/// Returns the reason that the app rejects the report.
pub fn accept(report: &BatchReport, first: i64, last: i64, writes: Writes) -> Result<i64, String> {
    if writes.refused > 0 && writes.done == 0 {
        return Err(format!(
            "the server refused {} note writes and accepted none",
            writes.refused
        ));
    }
    match report.status {
        ReportStatus::Error => Err(format!("the agent reported an error: {}", report.message)),
        ReportStatus::Ok | ReportStatus::Nothing => {
            if report.from_seq > first || report.to_seq < first {
                Err(format!(
                    "the report covers {}..{} but the batch starts at {first}",
                    report.from_seq, report.to_seq
                ))
            } else if report.status == ReportStatus::Nothing && !report.note_ids.is_empty() {
                Err("the report says nothing to note but lists notes".to_owned())
            } else {
                Ok(report.to_seq.min(last))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(status: ReportStatus, from: i64, to: i64, notes: &[&str]) -> BatchReport {
        BatchReport {
            status,
            from_seq: from,
            to_seq: to,
            note_ids: notes.iter().map(|id| (*id).to_owned()).collect(),
            message: "m".to_owned(),
        }
    }

    #[test]
    fn a_batch_waits_for_quiet_but_not_for_ever() {
        let policy = BatchPolicy::default();
        assert!(!policy.due(0, 99_999, 99_999), "no turns, no batch");
        assert!(!policy.due(3, 1_000, 5_000), "the user still speaks");
        assert!(policy.due(3, 4_000, 5_000), "quiet");
        assert!(
            policy.due(3, 100, 30_000),
            "the oldest turn waited too long"
        );
    }

    #[test]
    fn a_run_ends_on_any_limit() {
        let policy = RestartPolicy::default();
        assert!(!policy.restart(1, 1_000, 1_000), "fresh");
        assert!(policy.restart(10, 0, 0), "batches");
        assert!(policy.restart(0, 20_000, 0), "tokens");
        assert!(policy.restart(0, 0, 30 * 60 * 1_000), "age");
    }

    #[test]
    fn the_backoff_doubles_and_stops_at_five_minutes() {
        let steps: Vec<u64> = (0..=10).map(backoff_ms).collect();
        assert_eq!(&steps[..5], &[0, 2_000, 4_000, 8_000, 16_000], "start");
        assert_eq!(steps[9], 300_000, "capped");
        assert_eq!(backoff_ms(200), 300_000, "no overflow");
    }

    #[test]
    fn a_refusal_is_the_whole_answer() {
        for (text, class) in [
            (
                "You've hit your session limit · resets 3pm (Europe/Berlin)",
                Refusal::Quota,
            ),
            ("You've hit your usage limit", Refusal::Quota),
            ("Claude AI usage limit reached|1797375600", Refusal::Quota),
            ("Credit balance is too low", Refusal::Quota),
            (
                "API Error: 429 {\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\"}}",
                Refusal::RateLimit,
            ),
            ("API Error: 529 Overloaded", Refusal::RateLimit),
            ("Prompt is too long", Refusal::Overflow),
            (
                "API Error: 400 {\"message\":\"prompt is too long: 210000 tokens > 200000 maximum\"}",
                Refusal::Overflow,
            ),
            ("Not logged in · Please run /login", Refusal::Auth),
            ("Invalid API key · Fix external API key", Refusal::Auth),
            ("OAuth token has expired", Refusal::Auth),
        ] {
            assert_eq!(refusal(text), Some(class), "{text}");
        }
    }

    #[test]
    fn prose_that_uses_the_words_is_no_refusal() {
        let long = format!("You've hit your limit. {}", "More words. ".repeat(40));
        for text in [
            "",
            "You've hit your stride.",
            "I read 3 turns. The user said they hit their usage limit at work, so I wrote a note.",
            "The prompt is too long to keep, so I wrote a summary.",
            "API Error: 400 invalid tool input",
            long.as_str(),
        ] {
            assert_eq!(refusal(text), None, "{text}");
        }
    }

    #[test]
    fn the_agent_never_starts_without_consent() {
        let mut switch = Switch::default();
        assert_eq!(switch.click(), Click::AskConsent, "first click asks");
        assert!(!switch.enabled(), "still off");
        assert_eq!(switch.click(), Click::AskConsent, "cancel leaves it asking");
        switch.agree();
        assert!(switch.enabled() && switch.consented(), "agree turns it on");
        assert_eq!(switch.click(), Click::TurnOff, "second click");
        assert_eq!(
            switch.click(),
            Click::TurnOn,
            "later it needs no new consent"
        );
    }

    #[test]
    fn a_saved_switch_cannot_be_on_without_consent() {
        assert!(!Switch::new(true, false).enabled(), "forged state");
        assert!(Switch::new(true, true).enabled(), "good state");
    }

    #[test]
    fn the_state_follows_the_switch_then_the_machine() {
        let on = Switch::new(true, true);
        let off = Switch::new(false, true);
        assert_eq!(
            state(off, Availability::Ready, None),
            AgentState::Off,
            "off"
        );
        assert_eq!(
            state(Switch::default(), Availability::Ready, None),
            AgentState::Off,
            "never asked"
        );
        assert_eq!(
            state(on, Availability::NotInstalled, None),
            AgentState::NotInstalled,
            "missing"
        );
        assert_eq!(
            state(on, Availability::NotLoggedIn, None),
            AgentState::NotLoggedIn,
            "no login"
        );
        assert_eq!(
            state(on, Availability::Ready, None),
            AgentState::Running,
            "running"
        );
        assert_eq!(
            state(on, Availability::Ready, Some(&PauseReason::RateLimited)),
            AgentState::Paused {
                reason: PauseReason::RateLimited
            },
            "paused"
        );
    }

    #[test]
    fn a_batch_whose_writes_were_all_refused_is_not_done() {
        let ok = report(ReportStatus::Ok, 5, 9, &["A"]);
        let refused = Writes {
            done: 0,
            refused: 2,
        };
        assert!(accept(&ok, 5, 9, refused).is_err(), "all refused");
        let nothing = report(ReportStatus::Nothing, 5, 9, &[]);
        assert!(
            accept(&nothing, 5, 9, refused).is_err(),
            "nothing after a refusal"
        );
        let mixed = Writes {
            done: 1,
            refused: 1,
        };
        assert_eq!(
            accept(&ok, 5, 9, mixed),
            Ok(9),
            "the agent fixed it and wrote"
        );
    }

    #[test]
    fn a_report_must_reach_the_start_of_the_batch() {
        assert_eq!(
            accept(
                &report(ReportStatus::Ok, 5, 9, &["A"]),
                5,
                9,
                Writes::default()
            ),
            Ok(9),
            "exact"
        );
        assert_eq!(
            accept(
                &report(ReportStatus::Nothing, 4, 12, &[]),
                5,
                9,
                Writes::default()
            ),
            Ok(9),
            "wider is cut"
        );
        assert_eq!(
            accept(
                &report(ReportStatus::Ok, 5, 7, &[]),
                5,
                9,
                Writes::default()
            ),
            Ok(7),
            "partial: the rest comes next"
        );
        assert!(
            accept(
                &report(ReportStatus::Ok, 6, 9, &[]),
                5,
                9,
                Writes::default()
            )
            .is_err(),
            "starts late"
        );
        assert!(
            accept(
                &report(ReportStatus::Ok, 1, 4, &[]),
                5,
                9,
                Writes::default()
            )
            .is_err(),
            "ends before the batch"
        );
        assert!(
            accept(
                &report(ReportStatus::Error, 5, 9, &[]),
                5,
                9,
                Writes::default()
            )
            .is_err(),
            "error"
        );
        assert!(
            accept(
                &report(ReportStatus::Nothing, 5, 9, &["A"]),
                5,
                9,
                Writes::default()
            )
            .is_err(),
            "lies"
        );
    }
}
