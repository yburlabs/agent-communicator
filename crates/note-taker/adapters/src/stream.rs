//! Reads the lines that `claude -p --output-format stream-json` prints.

use note_taker_contract::{BatchReport, ReportStatus, SessionEvent};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

/// The tool through which the agent ends a batch.
pub(crate) const REPORT_TOOL: &str = "report_batch";

#[derive(Deserialize)]
struct ReportInput {
    status: String,
    from_seq: i64,
    to_seq: i64,
    #[serde(default)]
    note_ids: Vec<String>,
    #[serde(default)]
    message: String,
}

fn status(text: &str) -> Option<ReportStatus> {
    match text {
        "ok" => Some(ReportStatus::Ok),
        "nothing" => Some(ReportStatus::Nothing),
        "error" => Some(ReportStatus::Error),
        _ => None,
    }
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// The tools that write notes. A refused call must keep the batch in the queue.
const WRITE_TOOLS: [&str; 3] = ["write_note", "update_note", "link_notes"];

/// Reads the output lines of one session. A tool call and its result come in
/// separate lines, so it remembers the calls that wait for a result.
#[derive(Debug, Default)]
pub(crate) struct Parser {
    writes: HashSet<String>,
}

impl Parser {
    /// The events in one output line.
    pub(crate) fn line(&mut self, line: &str) -> Vec<SessionEvent> {
        let mut events = parse_line(line);
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return events;
        };
        let blocks = value
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        match value.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                for block in blocks {
                    let is_write = block.get("type").and_then(Value::as_str) == Some("tool_use")
                        && block
                            .get("name")
                            .and_then(Value::as_str)
                            .is_some_and(|name| WRITE_TOOLS.iter().any(|t| name.ends_with(t)));
                    if let (true, Some(id)) = (is_write, block.get("id").and_then(Value::as_str)) {
                        self.writes.insert(id.to_owned());
                    }
                }
            }
            Some("user") => {
                for block in blocks {
                    let waiting = block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| self.writes.remove(id));
                    if waiting {
                        events.push(SessionEvent::Write {
                            refused: block.get("is_error").and_then(Value::as_bool) == Some(true),
                        });
                    }
                }
            }
            _ => {}
        }
        events
    }
}

/// The events in one output line. A line that is not JSON, or that holds
/// nothing the app needs, gives no events.
fn parse_line(line: &str) -> Vec<SessionEvent> {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    match value.get("type").and_then(Value::as_str) {
        Some("assistant") => assistant(&value),
        Some("system") if value.get("subtype").and_then(Value::as_str) == Some("api_retry") => {
            vec![SessionEvent::Retry {
                error: value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_owned(),
                delay_ms: number(&value, "retry_delay_ms"),
            }]
        }
        Some("result") => vec![SessionEvent::Answer {
            text: value
                .get("result")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            error: value.get("is_error").and_then(Value::as_bool) == Some(true),
        }],
        Some("rate_limit_event") => limit(&value),
        _ => Vec::new(),
    }
}

/// A limit event of the account. Only a refusal matters: the app pauses
/// until the limit resets. An event that allows the call gives nothing.
fn limit(value: &Value) -> Vec<SessionEvent> {
    let Some(info) = value.get("rate_limit_info") else {
        return Vec::new();
    };
    if info.get("status").and_then(Value::as_str) != Some("rejected") {
        return Vec::new();
    }
    vec![SessionEvent::Limited {
        resets_at_ms: info
            .get("resetsAt")
            .and_then(Value::as_u64)
            .map(|seconds| seconds.saturating_mul(1_000)),
    }]
}

fn assistant(value: &Value) -> Vec<SessionEvent> {
    let Some(message) = value.get("message") else {
        return Vec::new();
    };
    let mut events = Vec::new();
    if let Some(usage) = message.get("usage") {
        let tokens = [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
            "output_tokens",
        ]
        .iter()
        .map(|key| number(usage, key))
        .sum();
        events.push(SessionEvent::Usage { tokens });
    }
    let blocks = message
        .get("content")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for block in blocks {
        let is_report = block.get("type").and_then(Value::as_str) == Some("tool_use")
            && block
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| name.ends_with(REPORT_TOOL));
        if !is_report {
            continue;
        }
        let parsed = block
            .get("input")
            .and_then(|input| serde_json::from_value::<ReportInput>(input.clone()).ok())
            .and_then(|input| {
                Some(BatchReport {
                    status: status(&input.status)?,
                    from_seq: input.from_seq,
                    to_seq: input.to_seq,
                    note_ids: input.note_ids,
                    message: input.message,
                })
            });
        if let Some(report) = parsed {
            events.push(SessionEvent::Report(report));
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_call_becomes_a_report() {
        let line = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"done"},{"type":"tool_use","name":"mcp__agent-communicator__report_batch","input":{"status":"ok","from_seq":3,"to_seq":7,"note_ids":["01A","01B"],"message":"two notes"}}],"usage":{"input_tokens":10,"cache_read_input_tokens":100,"output_tokens":5}}}"#;
        let events = parse_line(line);
        assert_eq!(
            events[0],
            SessionEvent::Usage { tokens: 115 },
            "context size"
        );
        assert_eq!(
            events[1],
            SessionEvent::Report(BatchReport {
                status: ReportStatus::Ok,
                from_seq: 3,
                to_seq: 7,
                note_ids: vec!["01A".to_owned(), "01B".to_owned()],
                message: "two notes".to_owned()
            }),
            "report"
        );
    }

    #[test]
    fn a_bad_report_is_no_report() {
        let wrong_status = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"report_batch","input":{"status":"maybe","from_seq":1,"to_seq":2}}]}}"#;
        assert!(parse_line(wrong_status).is_empty(), "unknown status");
        let missing = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"report_batch","input":{"status":"ok"}}]}}"#;
        assert!(parse_line(missing).is_empty(), "missing range");
        let other_tool = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"write_note","input":{}}]}}"#;
        assert!(parse_line(other_tool).is_empty(), "other tool");
    }

    #[test]
    fn a_retry_event_carries_the_error_and_the_delay() {
        let line = r#"{"type":"system","subtype":"api_retry","attempt":1,"retry_delay_ms":2000,"error":"rate_limit"}"#;
        assert_eq!(
            parse_line(line),
            vec![SessionEvent::Retry {
                error: "rate_limit".to_owned(),
                delay_ms: 2_000
            }],
            "retry"
        );
    }

    #[test]
    fn a_refused_write_is_told_when_its_result_comes() {
        let mut parser = Parser::default();
        let call = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"mcp__agent-communicator__write_note","input":{}},{"type":"tool_use","id":"t2","name":"mcp__agent-communicator__search_notes","input":{}}]}}"#;
        assert!(parser.line(call).is_empty(), "a call alone says nothing");
        let result = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"x"},{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"bad"}]}}"#;
        assert_eq!(
            parser.line(result),
            vec![SessionEvent::Write { refused: true }],
            "only the write counts"
        );
        let done = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t3","name":"update_note","input":{}}]}}"#;
        parser.line(done);
        let ok = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t3","content":"{}"}]}}"#;
        assert_eq!(
            parser.line(ok),
            vec![SessionEvent::Write { refused: false }]
        );
    }

    #[test]
    fn the_end_of_a_turn_carries_its_text() {
        let line = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":429,"result":"You've hit your session limit · resets 3pm","session_id":"s"}"#;
        assert_eq!(
            parse_line(line),
            vec![SessionEvent::Answer {
                text: "You've hit your session limit · resets 3pm".to_owned(),
                error: true
            }],
            "answer"
        );
    }

    #[test]
    fn only_a_rejected_limit_event_counts() {
        // The shape of Claude Code 2.1.341.
        let allowed = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1797375600,"rateLimitType":"seven_day","unifiedWindows":{"seven_day":{"utilization":0.2,"resetsAt":1797375600,"status":"allowed"}}},"session_id":"s"}"#;
        assert!(parse_line(allowed).is_empty(), "allowed");
        let rejected = allowed.replacen("\"allowed\"", "\"rejected\"", 1);
        assert_eq!(
            parse_line(&rejected),
            vec![SessionEvent::Limited {
                resets_at_ms: Some(1_797_375_600_000)
            }],
            "rejected"
        );
        let unknown = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}}"#;
        assert_eq!(
            parse_line(unknown),
            vec![SessionEvent::Limited { resets_at_ms: None }],
            "no reset time"
        );
    }

    #[test]
    fn noise_gives_nothing() {
        for line in [
            "",
            "not json",
            r#"{"type":"system","subtype":"init"}"#,
            r#"{"type":"user"}"#,
            r#"{"type":"rate_limit_event"}"#,
            "[]",
        ] {
            assert!(parse_line(line).is_empty(), "{line:?}");
        }
    }
}
