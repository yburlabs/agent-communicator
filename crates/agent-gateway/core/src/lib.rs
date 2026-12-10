//! The domain and use cases of the `agent-gateway` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `agent-gateway-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_gateway_contract::{DEFAULT_LIMIT, GatewayError, MAX_LIMIT};
use transcript_journal_contract::{Cursor, Journal, JournalError, Utterance};

fn failed(error: &JournalError) -> GatewayError {
    GatewayError {
        reason: error.to_string(),
    }
}

fn clamp(limit: Option<usize>) -> usize {
    limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
}

/// A consumer name is 1 to 64 letters, digits, `-`, `_` or `.`, such as `claude-code`.
fn check_consumer(consumer: &str) -> Result<(), GatewayError> {
    let ok = !consumer.is_empty()
        && consumer.chars().count() <= 64
        && consumer
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(GatewayError {
            reason: format!(
                "consumer {consumer:?} must be 1 to 64 letters, digits, '-', '_' or '.'"
            ),
        })
    }
}

/// What agents can ask of the transcript journal.
#[derive(Clone)]
pub struct Gateway {
    journal: Arc<dyn Journal>,
}

impl std::fmt::Debug for Gateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Gateway")
    }
}

impl Gateway {
    /// Serve agents from `journal`.
    #[must_use]
    pub fn new(journal: Arc<dyn Journal>) -> Self {
        Self { journal }
    }

    /// The turns after the cursor of `consumer`, oldest first. The cursor does
    /// not move until the agent calls [`Gateway::ack`], so a lost answer is not a lost turn.
    ///
    /// # Errors
    ///
    /// Returns an error if the consumer name is bad or the journal fails.
    pub fn transcripts_since(
        &self,
        consumer: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Utterance>, GatewayError> {
        check_consumer(consumer)?;
        let cursor = self.journal.cursor_of(consumer).map_err(|e| failed(&e))?;
        self.journal
            .read_since(cursor, clamp(limit))
            .map_err(|e| failed(&e))
    }

    /// The turns that match `query`, best first.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal fails.
    pub fn search_transcripts(
        &self,
        query: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Utterance>, GatewayError> {
        self.journal
            .search(query, clamp(limit))
            .map_err(|e| failed(&e))
    }

    /// The turns `from_seq` to `to_seq`, oldest first, at most `limit`. A note cites them as its source.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal fails.
    pub fn turns_between(
        &self,
        from_seq: i64,
        to_seq: i64,
        limit: Option<usize>,
    ) -> Result<Vec<Utterance>, GatewayError> {
        let wanted = usize::try_from(to_seq - from_seq + 1).unwrap_or(0);
        self.journal
            .read_since(Cursor(from_seq.max(1) - 1), clamp(limit).min(wanted))
            .map_err(|e| failed(&e))
    }

    /// Say that `consumer` has handled every turn up to and including `upto`.
    ///
    /// # Errors
    ///
    /// Returns an error if the name is bad, `upto` is past the newest turn, or the journal fails.
    pub fn ack(&self, consumer: &str, upto: i64) -> Result<(), GatewayError> {
        check_consumer(consumer)?;
        let latest = self.journal.latest().map_err(|e| failed(&e))?;
        if upto < 0 || upto > latest.0 {
            return Err(GatewayError {
                reason: format!("upto {upto} must lie in 0..{}", latest.0),
            });
        }
        self.journal
            .ack(consumer, Cursor(upto))
            .map_err(|e| failed(&e))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use transcript_journal_contract::NewUtterance;

    use super::*;

    #[derive(Default)]
    struct Memory {
        rows: Mutex<Vec<Utterance>>,
        cursors: Mutex<Vec<(String, i64)>>,
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    impl Journal for Memory {
        fn append(&self, utterance: NewUtterance) -> Result<Utterance, JournalError> {
            let row = {
                let mut rows = lock(&self.rows);
                let seq = i64::try_from(rows.len()).unwrap_or(0) + 1;
                let row = Utterance {
                    seq,
                    session_id: utterance.session_id,
                    channel: utterance.channel,
                    started_at_ms: utterance.started_at_ms,
                    ended_at_ms: utterance.ended_at_ms,
                    text: utterance.text,
                    language: utterance.language,
                    engine: utterance.engine,
                };
                rows.push(row.clone());
                row
            };
            Ok(row)
        }

        fn read_since(&self, cursor: Cursor, limit: usize) -> Result<Vec<Utterance>, JournalError> {
            Ok(lock(&self.rows)
                .iter()
                .filter(|u| u.seq > cursor.0)
                .take(limit)
                .cloned()
                .collect())
        }

        fn search(&self, query: &str, limit: usize) -> Result<Vec<Utterance>, JournalError> {
            Ok(lock(&self.rows)
                .iter()
                .filter(|u| u.text.contains(query))
                .take(limit)
                .cloned()
                .collect())
        }

        fn latest(&self) -> Result<Cursor, JournalError> {
            Ok(Cursor(i64::try_from(lock(&self.rows).len()).unwrap_or(0)))
        }

        fn ack(&self, consumer: &str, cursor: Cursor) -> Result<(), JournalError> {
            lock(&self.cursors).push((consumer.to_owned(), cursor.0));
            Ok(())
        }

        fn cursor_of(&self, consumer: &str) -> Result<Cursor, JournalError> {
            let cursors = lock(&self.cursors);
            Ok(Cursor(
                cursors
                    .iter()
                    .rev()
                    .find(|(c, _)| c == consumer)
                    .map_or(0, |(_, n)| *n),
            ))
        }
    }

    fn gateway(texts: &[&str]) -> Gateway {
        let memory = Arc::new(Memory::default());
        for text in texts {
            memory
                .append(NewUtterance {
                    session_id: "s".to_owned(),
                    channel: "input:mic".to_owned(),
                    started_at_ms: 0,
                    ended_at_ms: 1,
                    text: (*text).to_owned(),
                    language: None,
                    engine: "e".to_owned(),
                })
                .unwrap();
        }
        let journal: Arc<dyn Journal> = memory;
        Gateway::new(journal)
    }

    #[test]
    fn the_cursor_moves_only_on_ack() {
        let gateway = gateway(&["one", "two", "three"]);
        assert_eq!(
            gateway.transcripts_since("agent", None).unwrap().len(),
            3,
            "all new"
        );
        assert_eq!(
            gateway.transcripts_since("agent", None).unwrap().len(),
            3,
            "not acked: the same"
        );
        gateway.ack("agent", 2).unwrap();
        let rest = gateway.transcripts_since("agent", None).unwrap();
        assert_eq!(
            rest.iter().map(|u| u.seq).collect::<Vec<_>>(),
            vec![3],
            "after the ack"
        );
        assert_eq!(
            gateway.transcripts_since("other", Some(1)).unwrap().len(),
            1,
            "own cursor and limit"
        );
    }

    #[test]
    fn bad_input_gets_a_reason() {
        let gateway = gateway(&["one"]);
        assert!(
            gateway.transcripts_since("bad name", None).is_err(),
            "space in the name"
        );
        assert!(gateway.transcripts_since("", None).is_err(), "empty name");
        assert!(gateway.ack("agent", 2).is_err(), "past the newest turn");
        assert!(gateway.ack("agent", -1).is_err(), "negative");
    }

    #[test]
    fn turns_between_gives_a_range() {
        let gateway = gateway(&["a", "b", "c", "d"]);
        let seqs = |from, to, limit| {
            gateway
                .turns_between(from, to, limit)
                .unwrap()
                .iter()
                .map(|u| u.seq)
                .collect::<Vec<_>>()
        };
        assert_eq!(seqs(2, 3, None), vec![2, 3], "range");
        assert_eq!(seqs(2, 4, Some(2)), vec![2, 3], "limit");
        assert!(seqs(3, 2, None).is_empty(), "backwards");
    }

    #[test]
    fn search_finds_text_and_clamps_the_limit() {
        let gateway = gateway(&["buy milk", "call anna"]);
        assert_eq!(
            gateway.search_transcripts("milk", None).unwrap().len(),
            1,
            "match"
        );
        assert_eq!(
            gateway.search_transcripts("a", Some(0)).unwrap().len(),
            1,
            "limit 0 becomes 1"
        );
    }
}
