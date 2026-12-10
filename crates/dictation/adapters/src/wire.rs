//! The messages that the worker writes to the app, one JSON object a line.

use dictation_contract::{TranscriptEvent, Word};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct WireWord {
    text: String,
    start: f64,
    end: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WireEvent {
    Partial { text: String },
    Commit { words: Vec<WireWord> },
    Replace { words: Vec<WireWord> },
    Language { code: String },
    EndOfTurn { at: f64, probability: f32 },
}

/// One line from the worker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    /// The worker loaded the model and waits for audio.
    Ready,
    /// The events that one message of audio caused.
    Events {
        /// The events, in order.
        events: Vec<serde_json::Value>,
    },
    /// The worker failed and stops.
    Failed {
        /// Why it failed.
        reason: String,
    },
}

fn to_wire_words(words: &[Word]) -> Vec<WireWord> {
    words
        .iter()
        .map(|w| WireWord {
            text: w.text.clone(),
            start: w.start,
            end: w.end,
        })
        .collect()
}

fn from_wire_words(words: Vec<WireWord>) -> Vec<Word> {
    words
        .into_iter()
        .map(|w| Word {
            text: w.text,
            start: w.start,
            end: w.end,
        })
        .collect()
}

fn to_wire(event: &TranscriptEvent) -> WireEvent {
    match event {
        TranscriptEvent::Partial { text } => WireEvent::Partial { text: text.clone() },
        TranscriptEvent::Commit { words } => WireEvent::Commit {
            words: to_wire_words(words),
        },
        TranscriptEvent::Replace { words } => WireEvent::Replace {
            words: to_wire_words(words),
        },
        TranscriptEvent::Language { code } => WireEvent::Language { code: code.clone() },
        TranscriptEvent::EndOfTurn { at, probability } => WireEvent::EndOfTurn {
            at: *at,
            probability: *probability,
        },
    }
}

fn from_wire(event: WireEvent) -> TranscriptEvent {
    match event {
        WireEvent::Partial { text } => TranscriptEvent::Partial { text },
        WireEvent::Commit { words } => TranscriptEvent::Commit {
            words: from_wire_words(words),
        },
        WireEvent::Replace { words } => TranscriptEvent::Replace {
            words: from_wire_words(words),
        },
        WireEvent::Language { code } => TranscriptEvent::Language { code },
        WireEvent::EndOfTurn { at, probability } => TranscriptEvent::EndOfTurn { at, probability },
    }
}

/// Make the reply for a list of events.
#[must_use]
pub fn events_reply(events: &[TranscriptEvent]) -> Reply {
    let events = events
        .iter()
        .filter_map(|e| serde_json::to_value(to_wire(e)).ok())
        .collect();
    Reply::Events { events }
}

/// Read the events of a reply. Returns `None` for an event that this
/// version does not know.
#[must_use]
pub fn reply_events(events: Vec<serde_json::Value>) -> Vec<TranscriptEvent> {
    events
        .into_iter()
        .filter_map(|v| serde_json::from_value::<WireEvent>(v).ok())
        .map(from_wire)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<TranscriptEvent> {
        vec![
            TranscriptEvent::Partial {
                text: "при".to_owned(),
            },
            TranscriptEvent::Commit {
                words: vec![Word {
                    text: "Привет.".to_owned(),
                    start: 0.5,
                    end: 1.0,
                }],
            },
            TranscriptEvent::Replace {
                words: vec![Word {
                    text: "Hi.".to_owned(),
                    start: 0.0,
                    end: 0.5,
                }],
            },
            TranscriptEvent::Language {
                code: "ru".to_owned(),
            },
            TranscriptEvent::EndOfTurn {
                at: 1.5,
                probability: 0.75,
            },
        ]
    }

    #[test]
    fn events_survive_a_round_trip_through_json() {
        let line = serde_json::to_string(&events_reply(&sample())).unwrap();
        let Reply::Events { events } = serde_json::from_str(&line).unwrap() else {
            panic!("not an events reply: {line}");
        };
        assert_eq!(reply_events(events), sample(), "same events");
    }

    #[test]
    fn an_unknown_event_is_dropped() {
        let unknown = serde_json::json!({"type": "from_the_future"});
        assert!(reply_events(vec![unknown]).is_empty(), "dropped");
    }

    #[test]
    fn the_control_replies_use_a_type_tag() {
        assert_eq!(
            serde_json::to_string(&Reply::Ready).unwrap(),
            r#"{"type":"ready"}"#,
            "ready"
        );
        assert_eq!(
            serde_json::to_string(&Reply::Failed {
                reason: "x".to_owned()
            })
            .unwrap(),
            r#"{"type":"failed","reason":"x"}"#,
            "failed"
        );
    }
}
