//! The domain and use cases of the `transcript-journal` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `transcript-journal-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use dictation_contract::Turn;
use transcript_journal_contract::NewUtterance;

/// What the journal needs to know about a run of dictation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    /// The id of the run.
    pub session_id: String,
    /// When the run started, in milliseconds since the Unix epoch.
    pub started_at_ms: i64,
    /// The engine and model that listen, such as `tinyasr en-ru-uk`.
    pub engine: String,
}

/// Seconds from the start of the session to milliseconds, rounded.
fn millis(seconds: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a session lasts far less than 2^63 ms"
    )]
    #[expect(clippy::as_conversions, reason = "f64 has no TryFrom to i64")]
    let ms = (seconds * 1000.0).round() as i64;
    ms
}

/// Turn a finished [`Turn`] into the utterance that the journal stores. The
/// times of the turn are seconds from the start of the session.
/// Returns `None` for a turn with no words.
#[must_use]
pub fn record(session: &SessionInfo, turn: &Turn) -> Option<NewUtterance> {
    let text = turn.text.trim();
    if text.is_empty() {
        return None;
    }
    let started_at_ms = session
        .started_at_ms
        .saturating_add(millis(turn.started_at));
    let ended_at_ms = session
        .started_at_ms
        .saturating_add(millis(turn.ended_at))
        .max(started_at_ms);
    Some(NewUtterance {
        session_id: session.session_id.clone(),
        channel: turn.channel.id(),
        started_at_ms,
        ended_at_ms,
        text: text.to_owned(),
        language: turn.language.clone(),
        engine: session.engine.clone(),
    })
}

#[cfg(test)]
mod tests {
    use dictation_contract::Channel;

    use super::*;

    fn session() -> SessionInfo {
        SessionInfo {
            session_id: "s1".to_owned(),
            started_at_ms: 1_000_000,
            engine: "tinyasr en-ru-uk".to_owned(),
        }
    }

    fn turn(text: &str, started_at: f64, ended_at: f64) -> Turn {
        Turn {
            channel: Channel::SystemOutput,
            text: text.to_owned(),
            language: Some("ru".to_owned()),
            started_at,
            ended_at,
        }
    }

    #[test]
    fn a_turn_becomes_an_utterance_with_wall_clock_times() {
        let utterance = record(&session(), &turn(" Привет. ", 1.5, 2.25)).unwrap();
        assert_eq!(utterance.text, "Привет.", "trimmed");
        assert_eq!(utterance.channel, "output:system", "channel id");
        assert_eq!(
            (utterance.started_at_ms, utterance.ended_at_ms),
            (1_001_500, 1_002_250),
            "times"
        );
        assert_eq!(utterance.language.as_deref(), Some("ru"), "language");
        assert_eq!(utterance.session_id, "s1", "session");
    }

    #[test]
    fn an_empty_turn_is_not_recorded() {
        assert_eq!(record(&session(), &turn("  ", 0.0, 1.0)), None, "no words");
    }

    #[test]
    fn the_end_never_comes_before_the_start() {
        let utterance = record(&session(), &turn("a", 5.0, 4.0)).unwrap();
        assert_eq!(utterance.ended_at_ms, utterance.started_at_ms, "clamped");
    }
}
