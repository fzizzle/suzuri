//! Claude Code as the partner. `Wire` knows the lines the program reads and
//! writes, and nothing else does.

use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde::Deserialize;
use serde_json::json;

use crate::partner::{Message, MessagePart, Opening, PartnerEvent, Problem, TurnId};

/// The instructions may be seen by every program of the computer. The note may
/// not, so it goes through stdin.
fn arguments(model: &str, instructions: &str) -> Vec<String> {
    [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--verbose",
        "--no-session-persistence",
        "--system-prompt",
        instructions,
        "--model",
        model,
        "--effort",
        "low",
        "--tools",
        "",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--setting-sources",
        "",
    ]
    .map(String::from)
    .to_vec()
}

/// Whether Claude Code may see this variable of our environment. The rest would
/// change who pays, which model answers or how it thinks, or tell it that it
/// runs inside another Claude Code.
fn keeps_variable(name: &str) -> bool {
    match name {
        "CLAUDE_CONFIG_DIR" | "CLAUDE_CODE_OAUTH_TOKEN" => true,
        "MAX_THINKING_TOKENS" | "FORCE_PROMPT_CACHING_5M" => false,
        _ => !name.starts_with("ANTHROPIC_") && !name.starts_with("CLAUDE"),
    }
}

/// One session in Claude Code's language: JSON, one value to a line.
///
/// One turn at a time goes out. Claude Code may merge messages that are sent
/// close together into one turn, and then the results no longer match the
/// questions. So a question waits here for the result of the turn before it.
#[derive(Debug, Default)]
struct Wire {
    ready: bool,
    /// The opening failed or the program ended, and this has been told.
    over: bool,
    running: Option<Running>,
    waiting: Option<(TurnId, Message)>,
    interrupts: u64,
    limit_until: Option<i64>,
}

#[derive(Debug, Default)]
struct Running {
    /// `None` for the opening.
    turn: Option<TurnId>,
    stopped: bool,
    /// What came in pieces and has not come as a whole yet.
    streamed: String,
    error: Option<String>,
}

impl Wire {
    fn open(&mut self, opening: Opening) -> Vec<String> {
        self.running = Some(Running::default());
        vec![user_line(&opening.message)]
    }

    fn ask(&mut self, turn: TurnId, message: Message) -> Vec<String> {
        if self.over {
            return Vec::new();
        }
        self.waiting = Some((turn, message));
        self.send_waiting()
    }

    /// The opening is never stopped, because every question needs it.
    fn stop(&mut self) -> Vec<String> {
        self.waiting = None;
        match &mut self.running {
            Some(running) if running.turn.is_some() && !running.stopped => running.stopped = true,
            _ => return Vec::new(),
        }
        self.interrupts += 1;
        let request = json!({
            "type": "control_request",
            "request_id": self.interrupts.to_string(),
            "request": { "subtype": "interrupt" },
        });
        vec![request.to_string()]
    }

    fn is_stopping(&self) -> bool {
        self.running.as_ref().is_some_and(|running| running.stopped)
    }

    /// Takes one line of the program. Gives the events, and the lines to write.
    fn read(&mut self, line: &str) -> (Vec<PartnerEvent>, Vec<String>) {
        // A new version may bring new kinds of lines, so what is not known is no error.
        let Ok(line) = serde_json::from_str::<Line>(line) else {
            return Default::default();
        };
        match line {
            Line::StreamEvent {
                event:
                    StreamEvent::ContentBlockDelta {
                        delta: Delta::TextDelta { text },
                    },
            } => {
                if let Some(running) = &mut self.running {
                    running.streamed.push_str(&text);
                }
                (self.text(text), Vec::new())
            }
            Line::Assistant { message, error } => {
                let Some(running) = &mut self.running else {
                    return Default::default();
                };
                // The text of an error is not an answer. It comes again in the result.
                if error.is_some() {
                    running.error = error;
                    return Default::default();
                }
                let text: String = message
                    .content
                    .into_iter()
                    .map(|block| block.text)
                    .collect();
                if text.is_empty() {
                    return Default::default();
                }
                let streamed = std::mem::take(&mut running.streamed);
                let rest = text.strip_prefix(&streamed).unwrap_or_default();
                (self.text(rest.to_string()), Vec::new())
            }
            Line::System {
                subtype,
                error_status,
            } if subtype == "api_retry" => {
                let problem = match error_status {
                    None => Problem::Offline,
                    Some(429 | 500..) => Problem::Busy,
                    Some(_) => return Default::default(),
                };
                let events = self
                    .running
                    .iter()
                    .filter(|running| !running.stopped)
                    .map(|running| PartnerEvent::Waiting {
                        turn: running.turn,
                        problem: problem.clone(),
                    })
                    .collect();
                (events, Vec::new())
            }
            Line::RateLimitEvent { rate_limit_info } => {
                self.limit_until = rate_limit_info
                    .resets_at
                    .filter(|_| rate_limit_info.status == "rejected")
                    .map(|seconds| seconds as i64);
                Default::default()
            }
            Line::Result(result) => self.finish(result),
            _ => Default::default(),
        }
    }

    /// The program has ended. Told once.
    fn ended(&mut self) -> Option<PartnerEvent> {
        self.running = None;
        self.waiting = None;
        if std::mem::replace(&mut self.over, true) {
            return None;
        }
        Some(PartnerEvent::Failed {
            turn: None,
            problem: Problem::Stopped,
        })
    }

    fn text(&self, text: String) -> Vec<PartnerEvent> {
        match &self.running {
            Some(Running {
                turn: Some(turn),
                stopped: false,
                ..
            }) if !text.is_empty() => vec![PartnerEvent::Text { turn: *turn, text }],
            _ => Vec::new(),
        }
    }

    fn finish(&mut self, result: TurnResult) -> (Vec<PartnerEvent>, Vec<String>) {
        let Some(running) = self.running.take() else {
            return Default::default();
        };
        let mut events = Vec::new();
        if running.stopped {
            return (events, self.send_waiting());
        }
        if result.is_error || result.subtype != "success" {
            let text = if result.result.is_empty() {
                result.errors.join(" ")
            } else {
                result.result
            };
            let mut problem = problem_of(running.error.as_deref(), result.api_error_status, &text);
            if let Problem::Limit { until } = &mut problem
                && running.error.as_deref() != Some("billing_error")
            {
                *until = self.limit_until;
            }
            events.push(PartnerEvent::Failed {
                turn: running.turn,
                problem,
            });
            if running.turn.is_none() {
                self.over = true;
                self.waiting = None;
            }
        } else if let Some(turn) = running.turn {
            events.push(PartnerEvent::Done { turn });
        } else {
            self.ready = true;
            events.push(PartnerEvent::Ready);
        }
        (events, self.send_waiting())
    }

    fn send_waiting(&mut self) -> Vec<String> {
        if !self.ready || self.running.is_some() {
            return Vec::new();
        }
        let Some((turn, message)) = self.waiting.take() else {
            return Vec::new();
        };
        self.running = Some(Running {
            turn: Some(turn),
            ..Running::default()
        });
        vec![user_line(&message)]
    }
}

/// `client_composed` keeps Claude Code from reading `@path` in a note as a
/// request for that file. It needs version 2.1.248.
fn user_line(message: &Message) -> String {
    let content: Vec<_> = message
        .parts
        .iter()
        .map(|part| match part {
            MessagePart::Text(text) => json!({ "type": "text", "text": text }),
            MessagePart::Picture(picture) => json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": "image/png",
                    "data": BASE64_STANDARD.encode(&picture.png),
                },
            }),
        })
        .collect();
    json!({
        "type": "user",
        "message": { "role": "user", "content": content },
        "parent_tool_use_id": null,
        "client_composed": true,
    })
    .to_string()
    // JSON allows these two as they are, but some readers end a line at them.
    .replace('\u{2028}', "\\u2028")
    .replace('\u{2029}', "\\u2029")
}

/// What went wrong, from the name of the error, the status of the answer and
/// the text of the result. Only here are Claude Code's errors known.
fn problem_of(error: Option<&str>, status: Option<u16>, text: &str) -> Problem {
    let text = text.trim();
    let lowercase = text.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|words| lowercase.contains(words));
    if status == Some(413) || says(&["prompt is too long"]) {
        return Problem::TooLong;
    }
    match (error, status) {
        (Some("authentication_failed" | "oauth_org_not_allowed"), _) | (_, Some(401)) => {
            Problem::SignedOut
        }
        (Some("billing_error"), _) => Problem::Limit { until: None },
        // A short pause for everybody has the same name as a used-up plan.
        (Some("rate_limit"), _) | (_, Some(429)) if says(&["not your usage limit"]) => {
            Problem::Busy
        }
        (Some("rate_limit"), _) | (_, Some(429)) => Problem::Limit { until: None },
        (Some("model_not_found"), _) => Problem::Unavailable(text.to_string()),
        (Some("overloaded" | "server_error"), None) => Problem::Offline,
        (Some("overloaded" | "server_error"), Some(_)) | (_, Some(500..)) => Problem::Busy,
        (Some("unknown") | None, None) if says(&["connect", "internet", "network"]) => {
            Problem::Offline
        }
        _ => Problem::Other(text.to_string()),
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line {
    StreamEvent {
        event: StreamEvent,
    },
    Assistant {
        message: AssistantMessage,
        error: Option<String>,
    },
    System {
        subtype: String,
        error_status: Option<u16>,
    },
    RateLimitEvent {
        rate_limit_info: RateLimitInfo,
    },
    Result(TurnResult),
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StreamEvent {
    ContentBlockDelta {
        delta: Delta,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Delta {
    TextDelta {
        text: String,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
struct AssistantMessage {
    #[serde(default)]
    content: Vec<Block>,
}

/// Only a text block has a text.
#[derive(Debug, Deserialize)]
struct Block {
    #[serde(default)]
    text: String,
}

#[derive(Debug, Deserialize)]
struct RateLimitInfo {
    status: String,
    #[serde(rename = "resetsAt")]
    resets_at: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct TurnResult {
    subtype: String,
    #[serde(default)]
    is_error: bool,
    api_error_status: Option<u16>,
    #[serde(default)]
    result: String,
    #[serde(default)]
    errors: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use indoc::indoc;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use crate::partner::Picture;

    // The lines are made by hand after the types of the agent SDK for this
    // version of Claude Code. None is a recording.
    const INIT: &str = r#"{"type":"system","subtype":"init","cwd":"/run/user/1000/suzuri-voice","session_id":"s","tools":[],"mcp_servers":[],"model":"claude-opus","permissionMode":"default","apiKeySource":"none","uuid":"u"}"#;
    const MESSAGE_START: &str = r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[],"model":"claude-opus","stop_reason":null,"usage":{"input_tokens":3,"output_tokens":1}}},"parent_tool_use_id":null,"session_id":"s","uuid":"u","ttft_ms":900}"#;
    const THINKING: &str = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Which line is meant?"}},"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#;
    const THOUGHT: &str = r#"{"type":"assistant","message":{"id":"msg_1","role":"assistant","content":[{"type":"thinking","thinking":"Which line is meant?","signature":"x"}],"stop_reason":null},"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#;
    const DONE: &str = r#"{"type":"result","subtype":"success","is_error":false,"api_error_status":null,"duration_ms":1500,"duration_api_ms":1400,"num_turns":1,"result":"Both sides cancel.","stop_reason":"end_turn","session_id":"s","total_cost_usd":0.01,"usage":{"input_tokens":3,"output_tokens":9},"permission_denials":[],"uuid":"u"}"#;
    const INTERRUPTED: [&str; 4] = [
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"1","response":{"still_queued":[]}}}"#,
        r#"{"type":"assistant","message":{"id":"msg_1","role":"assistant","content":[{"type":"text","text":"Both sides"}],"stop_reason":null},"aborted":true,"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]},"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#,
        r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":700,"duration_api_ms":600,"num_turns":1,"stop_reason":null,"session_id":"s","total_cost_usd":0.01,"usage":{"input_tokens":3,"output_tokens":2},"permission_denials":[],"errors":[],"terminal_reason":"aborted_streaming","uuid":"u"}"#,
    ];

    fn delta(text: &str) -> String {
        json!({
            "type": "stream_event",
            "event": {
                "type": "content_block_delta",
                "index": 1,
                "delta": { "type": "text_delta", "text": text },
            },
            "parent_tool_use_id": null,
            "session_id": "s",
        })
        .to_string()
    }

    fn whole(text: &str) -> String {
        json!({
            "type": "assistant",
            "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] },
            "parent_tool_use_id": null,
            "session_id": "s",
        })
        .to_string()
    }

    /// How a turn ends that failed: the error as a message, then as a result.
    fn failure(error: &str, status: Option<u16>, text: &str) -> [String; 2] {
        let message = json!({
            "type": "assistant",
            "message": {
                "model": "<synthetic>",
                "role": "assistant",
                "content": [{ "type": "text", "text": text }],
            },
            "parent_tool_use_id": null,
            "error": error,
            "session_id": "s",
        });
        let result = json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "api_error_status": status,
            "result": text,
            "stop_reason": "stop_sequence",
            "session_id": "s",
        });
        [message.to_string(), result.to_string()]
    }

    fn message(text: &str) -> Message {
        Message {
            parts: vec![MessagePart::Text(text.into())],
        }
    }

    fn opening() -> Opening {
        Opening {
            instructions: "Answer in one sentence.".into(),
            message: Message {
                parts: vec![
                    MessagePart::Text("1| # Beams".into()),
                    MessagePart::Text("Just say: ok".into()),
                ],
            },
            note_bytes: 9,
        }
    }

    fn read_all<'a>(
        wire: &mut Wire,
        lines: impl IntoIterator<Item = &'a str>,
    ) -> (Vec<PartnerEvent>, Vec<String>) {
        let mut all = (Vec::new(), Vec::new());
        for line in lines {
            let (events, out) = wire.read(line);
            all.0.extend(events);
            all.1.extend(out);
        }
        all
    }

    fn ready_wire() -> Wire {
        let mut wire = Wire::default();
        wire.open(opening());
        assert_eq!(
            read_all(&mut wire, [INIT, DONE]),
            (vec![PartnerEvent::Ready], vec![])
        );
        wire
    }

    fn asked_wire() -> Wire {
        let mut wire = ready_wire();
        assert_eq!(wire.ask(TurnId(1), message("Why?")).len(), 1);
        wire
    }

    fn text(turn: u64, text: &str) -> PartnerEvent {
        PartnerEvent::Text {
            turn: TurnId(turn),
            text: text.into(),
        }
    }

    fn done(turn: u64) -> PartnerEvent {
        PartnerEvent::Done { turn: TurnId(turn) }
    }

    #[test]
    fn the_opening_is_sent_as_it_is() {
        let lines = Wire::default().open(opening());
        assert_eq!(lines.len(), 1);
        let line: Value = serde_json::from_str(&lines[0]).expect("the line is JSON");
        assert_eq!(
            line["message"]["content"],
            json!([
                { "type": "text", "text": "1| # Beams" },
                { "type": "text", "text": "Just say: ok" },
            ])
        );
    }

    #[test]
    fn the_opening_is_not_heard() {
        let mut wire = Wire::default();
        wire.open(opening());
        let (delta, whole) = (delta("ok"), whole("ok"));
        let lines = [INIT, MESSAGE_START, &delta, &whole];
        assert_eq!(read_all(&mut wire, lines), (vec![], vec![]));
        assert_eq!(wire.read(DONE), (vec![PartnerEvent::Ready], vec![]));
    }

    #[test]
    fn a_turn_streams() {
        let mut wire = asked_wire();
        let (first, second, whole) = (
            delta("Both sides "),
            delta("cancel."),
            whole("Both sides cancel."),
        );
        let lines = [
            INIT,
            MESSAGE_START,
            THINKING,
            THOUGHT,
            &first,
            &second,
            &whole,
            DONE,
        ];
        assert_eq!(
            read_all(&mut wire, lines),
            (
                vec![text(1, "Both sides "), text(1, "cancel."), done(1)],
                vec![]
            )
        );
    }

    #[test]
    fn a_question_waits_for_the_opening() {
        let mut wire = Wire::default();
        wire.open(opening());
        assert!(wire.ask(TurnId(1), message("Why?")).is_empty());
        let (events, lines) = wire.read(DONE);
        assert_eq!(events, [PartnerEvent::Ready]);
        assert_eq!(lines, [user_line(&message("Why?"))]);
        assert_eq!(wire.read(DONE), (vec![done(1)], vec![]));
    }

    #[test]
    fn stopping_and_asking() {
        let mut wire = asked_wire();
        wire.read(&delta("Both sides"));
        assert!(!wire.is_stopping());

        let lines = wire.stop();
        assert_eq!(
            lines,
            [r#"{"type":"control_request","request_id":"1","request":{"subtype":"interrupt"}}"#]
        );
        assert!(wire.is_stopping());
        assert!(wire.stop().is_empty());
        assert!(wire.ask(TurnId(2), message("And then?")).is_empty());

        assert_eq!(wire.read(&delta(" cancel")), (vec![], vec![]));
        assert_eq!(
            read_all(&mut wire, INTERRUPTED),
            (vec![], vec![user_line(&message("And then?"))])
        );
        assert!(!wire.is_stopping());

        let answer = delta("Then integrate.");
        assert_eq!(
            read_all(&mut wire, [answer.as_str(), DONE]),
            (vec![text(2, "Then integrate."), done(2)], vec![])
        );

        wire.ask(TurnId(3), message("Why?"));
        assert!(wire.stop()[0].contains(r#""request_id":"2""#));
    }

    #[test]
    fn only_the_last_waiting_question_is_sent() {
        let mut wire = asked_wire();
        assert!(wire.ask(TurnId(2), message("And then?")).is_empty());
        assert!(wire.ask(TurnId(3), message("And after?")).is_empty());
        assert_eq!(
            wire.read(DONE),
            (vec![done(1)], vec![user_line(&message("And after?"))])
        );
        assert_eq!(wire.read(DONE), (vec![done(3)], vec![]));
    }

    #[test]
    fn stopping_drops_a_question_that_waits() {
        let mut wire = Wire::default();
        wire.open(opening());
        wire.ask(TurnId(1), message("Why?"));
        assert!(wire.stop().is_empty());
        assert!(!wire.is_stopping());
        assert_eq!(wire.read(DONE), (vec![PartnerEvent::Ready], vec![]));
        assert!(wire.stop().is_empty());
    }

    #[test]
    fn text_that_was_not_streamed_is_not_lost() {
        let answer = whole("Both sides cancel.");
        let start = delta("Both sides");
        for (lines, events) in [
            (vec![answer.as_str()], vec![text(1, "Both sides cancel.")]),
            (
                vec![&start, &answer],
                vec![text(1, "Both sides"), text(1, " cancel.")],
            ),
            // One message may hold several blocks, each of which comes by itself.
            (
                vec![&start, &answer, &answer],
                vec![
                    text(1, "Both sides"),
                    text(1, " cancel."),
                    text(1, "Both sides cancel."),
                ],
            ),
        ] {
            assert_eq!(read_all(&mut asked_wire(), lines), (events, vec![]));
        }
    }

    #[test]
    fn errors_are_named() {
        let limit = |until| Problem::Limit { until };
        for (error, status, words, problem) in [
            (
                "authentication_failed",
                None,
                "Not logged in · Please run /login",
                Problem::SignedOut,
            ),
            (
                "rate_limit",
                Some(429),
                "You've hit your limit",
                limit(Some(1_800_000_000)),
            ),
            (
                "rate_limit",
                Some(429),
                "Server is temporarily limiting requests (not your usage limit)",
                Problem::Busy,
            ),
            (
                "billing_error",
                Some(400),
                "Credit balance is too low",
                limit(None),
            ),
            ("overloaded", Some(529), "API Error: 529", Problem::Busy),
            ("server_error", Some(500), "API Error: 500", Problem::Busy),
            ("server_error", None, "API Error", Problem::Offline),
            (
                "unknown",
                None,
                "Unable to connect to API. Check your internet connection",
                Problem::Offline,
            ),
            (
                "invalid_request",
                Some(400),
                "Prompt is too long",
                Problem::TooLong,
            ),
            (
                "model_not_found",
                Some(404),
                "This model may not exist.",
                Problem::Unavailable("This model may not exist.".into()),
            ),
            (
                "account_on_hold",
                Some(403),
                "This account is on hold.",
                Problem::Other("This account is on hold.".into()),
            ),
        ] {
            let mut wire = asked_wire();
            wire.read(
                r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1800000000,"rateLimitType":"five_hour"},"session_id":"s"}"#,
            );
            let lines = failure(error, status, words);
            let failed = PartnerEvent::Failed {
                turn: Some(TurnId(1)),
                problem,
            };
            assert_eq!(
                read_all(&mut wire, lines.iter().map(String::as_str)),
                (vec![failed], vec![]),
                "{error}"
            );
            assert_eq!(wire.ask(TurnId(2), message("Again?")).len(), 1);
        }
    }

    #[test]
    fn a_failed_opening_is_told_once() {
        let mut wire = Wire::default();
        wire.open(opening());
        wire.ask(TurnId(1), message("Why?"));
        let lines = failure("authentication_failed", None, "Not logged in");
        let failed = PartnerEvent::Failed {
            turn: None,
            problem: Problem::SignedOut,
        };
        assert_eq!(
            read_all(&mut wire, lines.iter().map(String::as_str)),
            (vec![failed], vec![])
        );
        assert!(wire.ask(TurnId(2), message("Why?")).is_empty());
        assert_eq!(wire.ended(), None);
    }

    #[test]
    fn the_end_of_the_program_is_told_once() {
        let mut wire = asked_wire();
        let failed = PartnerEvent::Failed {
            turn: None,
            problem: Problem::Stopped,
        };
        assert_eq!(wire.ended(), Some(failed));
        assert_eq!(wire.ended(), None);
        assert!(wire.ask(TurnId(2), message("Why?")).is_empty());
        assert!(wire.stop().is_empty());
    }

    #[test]
    fn waiting_offline() {
        let retry = |status: Option<u16>| {
            json!({
                "type": "system",
                "subtype": "api_retry",
                "attempt": 1,
                "max_retries": 2,
                "retry_delay_ms": 600,
                "error_status": status,
                "error": "server_error",
                "session_id": "s",
            })
            .to_string()
        };
        let waiting = |turn, problem| (vec![PartnerEvent::Waiting { turn, problem }], vec![]);

        let mut wire = Wire::default();
        wire.open(opening());
        assert_eq!(wire.read(&retry(None)), waiting(None, Problem::Offline));

        let mut wire = asked_wire();
        let turn = Some(TurnId(1));
        assert_eq!(wire.read(&retry(None)), waiting(turn, Problem::Offline));
        assert_eq!(wire.read(&retry(Some(529))), waiting(turn, Problem::Busy));
        // It asks for a new token by itself.
        assert_eq!(wire.read(&retry(Some(401))), (vec![], vec![]));

        wire.stop();
        assert_eq!(wire.read(&retry(None)), (vec![], vec![]));
    }

    #[test]
    fn unknown_lines_are_ignored() {
        let mut wire = asked_wire();
        for line in [
            "",
            "Warning: something",
            "{",
            "[]",
            "{}",
            r#"{"type":"prompt_suggestion","suggestion":"Why?"}"#,
            r#"{"type":"system","subtype":"status","status":"requesting"}"#,
            r#"{"type":"stream_event","event":{"type":"ping"}}"#,
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"1"}}"#,
        ] {
            assert_eq!(wire.read(line), (vec![], vec![]), "{line}");
        }
        assert_eq!(wire.read(DONE), (vec![done(1)], vec![]));
        assert_eq!(wire.read(DONE), (vec![], vec![]));
    }

    #[test]
    fn user_lines_are_one_line() {
        let text = "See @lab.md\nand \"this\"\u{2028}too";
        let line = user_line(&Message {
            parts: vec![
                MessagePart::Text(text.into()),
                MessagePart::Picture(Arc::new(Picture {
                    png: vec![0, 1, 2, 255],
                    width: 1,
                    height: 1,
                })),
            ],
        });
        assert!(!line.contains(['\n', '\r', '\u{2028}']));
        assert_eq!(
            serde_json::from_str::<Value>(&line).expect("the line is JSON"),
            json!({
                "type": "user",
                "message": {
                    "role": "user",
                    "content": [
                        { "type": "text", "text": text },
                        {
                            "type": "image",
                            "source": {
                                "type": "base64",
                                "media_type": "image/png",
                                "data": "AAEC/w==",
                            },
                        },
                    ],
                },
                "parent_tool_use_id": null,
                "client_composed": true,
            })
        );
    }

    #[test]
    fn arguments_are_exact() {
        let expected = indoc! {"
            -p
            --input-format
            stream-json
            --output-format
            stream-json
            --include-partial-messages
            --verbose
            --no-session-persistence
            --system-prompt
            Answer briefly.
            --model
            opus
            --effort
            low
            --tools

            --strict-mcp-config
            --disable-slash-commands
            --setting-sources
        "};
        let arguments = arguments("opus", "Answer briefly.");
        assert_eq!(arguments.join("\n"), expected);
        assert_eq!(arguments.len(), 20);
    }

    #[test]
    fn variables() {
        for name in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "CLAUDECODE",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_EFFORT",
            "MAX_THINKING_TOKENS",
            "FORCE_PROMPT_CACHING_5M",
        ] {
            assert!(!keeps_variable(name), "{name}");
        }
        for name in [
            "CLAUDE_CONFIG_DIR",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "PATH",
            "HOME",
        ] {
            assert!(keeps_variable(name), "{name}");
        }
    }
}
