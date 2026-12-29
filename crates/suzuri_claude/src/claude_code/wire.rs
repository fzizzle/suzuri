//! Claude Code's JSON-lines wire protocol and error mapping.

use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde::{Deserialize, de::IgnoredAny};
use serde_json::json;

use crate::partner::{Message, MessagePart, PartnerEvent, Problem, TurnId};

/// One session in Claude Code's language: JSON, one value to a line.
///
/// One turn at a time goes out. Claude Code may merge messages that are sent
/// close together into one turn, and then the results no longer match the
/// questions. So a question waits here for the result of the turn before it.
#[derive(Debug, Default)]
pub(super) struct Wire {
    /// A line of the program was understood.
    pub(super) has_spoken: bool,
    ready: bool,
    /// The opening failed or the program ended, and this has been told.
    over: bool,
    running: Option<Running>,
    waiting: Option<(TurnId, Message)>,
    interrupts: u64,
    limit_until: Option<i64>,
    /// The last turn that ended well.
    pub(super) answered: Option<WholeAnswer>,
    /// The last turn failed because nothing came in time. Whether the connection
    /// or the service is at fault is not known here.
    pub(super) timed_out: bool,
}

#[derive(Debug, Default)]
pub(super) struct WholeAnswer {
    pub(super) text: String,
    pub(super) cost_usd: Option<f64>,
}

#[derive(Debug, Default)]
struct Running {
    /// `None` for the opening.
    turn: Option<TurnId>,
    stopped: bool,
    /// What came in pieces and has not come as a whole yet.
    streamed: String,
    /// The answer broke off, and nothing has come after that yet.
    broke_off: bool,
    /// Claude was asked for the rest of it, and not for the whole answer again.
    may_go_on: bool,
    /// All that was said, without what an answer that began again had said before.
    answer: String,
    error: Option<String>,
}

impl Running {
    /// Text that may follow an answer that broke off. Asked for the rest, Claude
    /// goes on in the middle of a word or begins again all the same. A beginning
    /// is known by its mark or capital letter, and marks need a line of their own.
    fn after_a_break(&mut self, text: String) -> String {
        let Some(first) = text.trim_start().chars().next() else {
            self.answer.push_str(&text);
            return text;
        };
        let broke_off = std::mem::take(&mut self.broke_off);
        let may_go_on = std::mem::take(&mut self.may_go_on);
        let goes_on = may_go_on && first != '@' && !first.is_uppercase();
        let begins_again = broke_off && !goes_on;
        if begins_again {
            self.answer.clear();
        }
        self.answer.push_str(&text);
        if begins_again {
            format!("\n{text}")
        } else {
            text
        }
    }
}

impl Wire {
    /// Without an opening, so that a question is sent at once.
    pub(super) fn without_opening() -> Self {
        Self {
            ready: true,
            ..Self::default()
        }
    }

    pub(super) fn open(&mut self, opening: &Message) -> Vec<String> {
        self.running = Some(Running::default());
        vec![user_line(opening)]
    }

    pub(super) fn ask(&mut self, turn: TurnId, message: Message) -> Vec<String> {
        if self.over {
            return Vec::new();
        }
        self.waiting = Some((turn, message));
        self.send_waiting()
    }

    /// The opening is never stopped, because every question needs it.
    pub(super) fn stop(&mut self) -> Vec<String> {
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

    pub(super) fn is_stopping(&self) -> bool {
        self.running.as_ref().is_some_and(|running| running.stopped)
    }

    /// Takes one line of the program. Gives the events, and the lines to write.
    pub(super) fn read(&mut self, line: &str) -> (Vec<PartnerEvent>, Vec<String>) {
        // A new version may bring new kinds of lines, so what is not known is no error.
        let Ok(line) = serde_json::from_str::<Line>(line) else {
            return Default::default();
        };
        self.has_spoken = true;
        match line {
            Line::StreamEvent {
                event: StreamEvent::MessageStart,
            } => {
                if let Some(running) = &mut self.running {
                    running.broke_off |= !std::mem::take(&mut running.streamed).is_empty();
                }
                Default::default()
            }
            Line::StreamEvent {
                event:
                    StreamEvent::ContentBlockDelta {
                        delta: Delta::TextDelta { text },
                    },
            } => {
                let Some(running) = &mut self.running else {
                    return Default::default();
                };
                running.streamed.push_str(&text);
                let text = running.after_a_break(text);
                (self.text(text), Vec::new())
            }
            // The student's own messages do not come back. This is Claude Code
            // asking for the rest of an answer.
            Line::User => {
                if let Some(running) = &mut self.running {
                    running.may_go_on = true;
                }
                Default::default()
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
                let rest = match text.strip_prefix(&streamed) {
                    Some(rest) => rest.to_string(),
                    None if streamed.contains(text.trim()) => String::new(),
                    None => {
                        running.broke_off = true;
                        text
                    }
                };
                let rest = running.after_a_break(rest);
                (self.text(rest), Vec::new())
            }
            Line::System {
                subtype,
                error,
                error_status,
                no_response,
            } if subtype == "api_retry" => {
                let problem = match (error.as_deref(), error_status) {
                    // In the middle of an answer it comes without a status.
                    (Some("overloaded"), _) | (_, Some(429 | 500..)) => Problem::Busy,
                    (_, None) if no_response.is_none() => Problem::Offline,
                    _ => return Default::default(),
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
    pub(super) fn ended(&mut self, problem: Problem) -> Option<PartnerEvent> {
        self.running = None;
        self.waiting = None;
        if std::mem::replace(&mut self.over, true) {
            return None;
        }
        Some(PartnerEvent::Failed {
            turn: None,
            problem,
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
        self.timed_out = is_time_out(result.api_error.as_deref());
        let mut events = Vec::new();
        if running.stopped {
            return (events, self.send_waiting());
        }
        if result.is_error || result.subtype != "success" {
            let text = result
                .result
                .unwrap_or_else(|| result.errors.unwrap_or_default().join(" "));
            let mut problem = problem_of(
                running.error.as_deref(),
                result.api_error.as_deref(),
                result.api_error_status,
                &text,
            );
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
            self.answered = Some(WholeAnswer {
                text: running.answer,
                cost_usd: result.total_cost_usd,
            });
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
/// request for that file. It needs `OLDEST_VERSION`.
pub(super) fn user_line(message: &Message) -> String {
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

fn is_time_out(cause: Option<&str>) -> bool {
    matches!(cause, Some("no_response" | "request_timeout"))
}

/// What went wrong, from the name of the error, its cause, the status of the
/// answer and the text of the result. Only here are Claude Code's errors known.
fn problem_of(
    error: Option<&str>,
    cause: Option<&str>,
    status: Option<u16>,
    text: &str,
) -> Problem {
    let text = text.trim();
    let lowercase = text.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|words| lowercase.contains(words));
    if status == Some(413) || says(&["prompt is too long", "context limit reached"]) {
        return Problem::TooLong;
    }
    if is_time_out(cause) {
        // It is not known whether the connection or the service is at fault.
        return Problem::Other(text.to_string());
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
        (Some("server_error" | "unknown") | None, None)
            if cause == Some("connection_failed") || says(&["connect", "internet", "network"]) =>
        {
            Problem::Offline
        }
        (Some("overloaded" | "server_error"), _) | (_, Some(500..)) => Problem::Busy,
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
        error: Option<String>,
        error_status: Option<u16>,
        /// There when Claude Code gave up waiting for the answer to begin.
        no_response: Option<IgnoredAny>,
    },
    User,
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
    MessageStart,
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
    api_error: Option<String>,
    api_error_status: Option<u16>,
    result: Option<String>,
    errors: Option<Vec<String>>,
    total_cost_usd: Option<f64>,
}
