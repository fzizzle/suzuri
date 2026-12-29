use super::wire::user_line;
use super::*;
use std::sync::Arc;

use indoc::indoc;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use crate::partner::Picture;

/// What Claude Code 2.1.353 really wrote, without ids, counts and costs. The
/// tests in `real_claude` of the voice mode show how most was brought about. For `overloaded`, `resumed`
/// and `timed_out` a script stood in for the service, not for Claude Code. The
/// other lines here are made by hand after the types of the agent SDK.
macro_rules! recorded {
    ($name:literal) => {
        include_str!(concat!("tests/recorded/", $name, ".jsonl")).lines()
    };
}

const INIT: &str = r#"{"type":"system","subtype":"init","cwd":"/run/user/1000/suzuri-voice","session_id":"s","tools":[],"mcp_servers":[],"model":"claude-opus","permissionMode":"default","apiKeySource":"none","uuid":"u"}"#;
const MESSAGE_START: &str = r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[],"model":"claude-opus","stop_reason":null,"usage":{"input_tokens":3,"output_tokens":1}}},"parent_tool_use_id":null,"session_id":"s","uuid":"u","ttft_ms":900}"#;
const THINKING: &str = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Which line is meant?"}},"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#;
const THOUGHT: &str = r#"{"type":"assistant","message":{"id":"msg_1","role":"assistant","content":[{"type":"thinking","thinking":"Which line is meant?","signature":"x"}],"stop_reason":null},"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#;
const DONE: &str = r#"{"type":"result","subtype":"success","is_error":false,"api_error_status":null,"duration_ms":1500,"duration_api_ms":1400,"num_turns":1,"result":"Both sides cancel.","stop_reason":"end_turn","session_id":"s","total_cost_usd":0.01,"usage":{"input_tokens":3,"output_tokens":9},"permission_denials":[],"uuid":"u"}"#;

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
    wire.open(&opening().message);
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

/// The words of all events together. Nothing but text may be among them.
fn joined(turn: u64, events: &[PartnerEvent]) -> String {
    let texts = events.iter().map(|event| match event {
        PartnerEvent::Text { turn: of, text } if *of == TurnId(turn) => text.as_str(),
        other => panic!("not a text of this turn: {other:?}"),
    });
    texts.collect()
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
    let lines = Wire::default().open(&opening().message);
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
    wire.open(&opening().message);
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
fn a_recorded_talk_is_read() {
    let mut wire = Wire::default();
    wire.open(&opening().message);
    assert_eq!(
        read_all(&mut wire, recorded!("opening")),
        (vec![PartnerEvent::Ready], vec![])
    );

    wire.ask(TurnId(1), message("Why is there a minus?"));
    let (mut events, lines) = read_all(&mut wire, recorded!("answer"));
    assert!(lines.is_empty());
    assert_eq!(events.pop(), Some(done(1)));
    assert_eq!(
        joined(1, &events),
        "@at 19\nThe minus is there because friction points up the slope while your axis \
         points down.\nThe block slides downward, so friction acts against that motion and \
         counts as negative along your axis."
    );
}

#[test]
fn the_whole_answer_is_kept_without_what_was_said_twice() {
    let answer = |recording: std::str::Lines<'static>| {
        let mut wire = asked_wire();
        read_all(&mut wire, recording);
        wire.answered.map(|answer| (answer.text, answer.cost_usd))
    };
    let (text, cost) = answer(recorded!("answer")).expect("an answer");
    assert!(text.starts_with("@at 19\nThe minus is there"), "{text}");
    assert_eq!(cost, Some(0.01));
    let (text, _) = answer(recorded!("broke_off")).expect("an answer");
    assert!(text.starts_with("A spring clock runs"), "{text}");
    assert_eq!(text.matches("A spring clock runs").count(), 1);
    assert!(text.ends_with("catching and releasing."), "{text}");
    let (text, _) = answer(recorded!("resumed")).expect("an answer");
    assert_eq!(
        text,
        "The mass cancels.\nThen the length and the period go together."
    );
    assert_eq!(answer(recorded!("lost")), None);
}

#[test]
fn a_question_waits_for_the_opening() {
    let mut wire = Wire::default();
    wire.open(&opening().message);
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
        wire.read(DONE),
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
fn a_recorded_interruption_is_read() {
    let is_answer = |line: &&str| !line.contains("control_response");
    for (recording, before) in [
        (recorded!("interrupted"), Some("@at 61\nThe weight splits")),
        // Before anything had come.
        (recorded!("interrupted_early"), None),
    ] {
        let mut wire = asked_wire();
        let (events, lines) = read_all(&mut wire, recording.clone().take_while(is_answer));
        let answer = joined(1, &events);
        assert!(answer.starts_with(before.unwrap_or_default()), "{answer}");
        assert_eq!(answer.is_empty(), before.is_none());
        assert!(lines.is_empty());

        wire.stop();
        wire.ask(TurnId(2), message("And then?"));
        assert_eq!(
            read_all(&mut wire, recording.skip_while(is_answer)),
            (vec![], vec![user_line(&message("And then?"))])
        );
    }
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
    wire.open(&opening().message);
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
fn an_answer_that_begins_again_is_not_lost() {
    let start = delta("Both sides");
    let other = whole("@at 12\nThe two terms cancel.");
    let (again, answer) = (delta("Both sides cancel."), whole("Both sides cancel."));
    let (padded, spaces) = (delta("\nBoth sides cancel.\n"), whole("Both sides cancel."));
    for (lines, events) in [
        // Without streaming, in other words. A mark is only read at the start of a line.
        (
            vec![start.as_str(), &other, DONE],
            vec![
                text(1, "Both sides"),
                text(1, "\n@at 12\nThe two terms cancel."),
                done(1),
            ],
        ),
        // Streamed again from its beginning.
        (
            vec![MESSAGE_START, &start, MESSAGE_START, &again, &answer, DONE],
            vec![
                text(1, "Both sides"),
                text(1, "\nBoth sides cancel."),
                done(1),
            ],
        ),
        // The same answer is not given twice for the space around it.
        (
            vec![&padded, &spaces, DONE],
            vec![text(1, "\nBoth sides cancel.\n"), done(1)],
        ),
    ] {
        assert_eq!(read_all(&mut asked_wire(), lines), (events, vec![]));
    }
}

#[test]
fn an_answer_that_broke_off_goes_on_or_begins_again() {
    const GO_ON: &str = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Resume directly from where it stops."}]},"isSynthetic":true,"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#;
    let start = delta("The mass cancels.\nThen the p");
    let answer_to = |lines: &[&str]| {
        let lines = [MESSAGE_START, &start].into_iter().chain(lines.to_vec());
        let (events, _) = read_all(&mut asked_wire(), lines);
        joined(1, &events).split_off("The mass cancels.\nThen the p".len())
    };
    for (next, read) in [
        ("eriod grows.", "eriod grows."),
        (" and L", " and L"),
        ("\nIt grows.", "\n\nIt grows."),
        ("The mass goes.", "\nThe mass goes."),
        ("À la fin", "\nÀ la fin"),
        ("@at 12\nThe mass", "\n@at 12\nThe mass"),
    ] {
        let (piece, message) = (delta(next), whole(next));
        let streamed = answer_to(&[GO_ON, MESSAGE_START, THINKING, &piece, &message]);
        assert_eq!(streamed, read, "{next}");
        // Nothing had come of an attempt before it.
        let later = answer_to(&[GO_ON, MESSAGE_START, THINKING, MESSAGE_START, &piece]);
        assert_eq!(later, read, "{next}");
        let not_streamed = answer_to(&[GO_ON, &message]);
        assert_eq!(not_streamed, read, "{next}");
    }

    // Without being asked for the rest, Claude always begins again.
    let formula = delta("[[p|the pressure]] cancels.");
    let again = "\n[[p|the pressure]] cancels.";
    assert_eq!(answer_to(&[MESSAGE_START, &formula]), again);
    // Nor does being asked count for the attempt after the next one.
    let rest = delta("eriod");
    assert_eq!(
        answer_to(&[GO_ON, MESSAGE_START, &rest, MESSAGE_START, &formula]),
        format!("eriod{again}")
    );
}

#[test]
fn a_recorded_answer_that_goes_on_is_read() {
    let (mut events, lines) = read_all(&mut asked_wire(), recorded!("resumed"));
    assert!(lines.is_empty());
    assert_eq!(events.pop(), Some(done(1)));
    assert_eq!(
        joined(1, &events),
        "The mass cancels.\nThen the length and the period go together."
    );
}

#[test]
fn a_recorded_overload_in_an_answer_is_read() {
    let (events, _) = read_all(&mut asked_wire(), recorded!("overloaded"));
    let (turn, problem) = (Some(TurnId(1)), Problem::Busy);
    let waiting = PartnerEvent::Waiting {
        turn,
        problem: problem.clone(),
    };
    assert_eq!(
        events,
        [
            text(1, "The mass"),
            waiting.clone(),
            text(1, "\nThe mass"),
            waiting,
            text(1, "\nThe mass"),
            PartnerEvent::Failed { turn, problem },
        ]
    );
}

#[test]
fn a_recorded_break_in_the_connection_is_read() {
    let (mut events, lines) = read_all(&mut asked_wire(), recorded!("broke_off"));
    assert!(lines.is_empty());
    assert_eq!(events.pop(), Some(done(1)));
    let waiting = PartnerEvent::Waiting {
        turn: Some(TurnId(1)),
        problem: Problem::Offline,
    };
    let break_at = events.iter().position(|event| *event == waiting);
    let again = events.split_off(break_at.expect("it tells of the break"));
    let first = "A spring clock runs on energy stored in a tightly wound coil of metal called \
                 the mainspring.\n";
    assert!(joined(1, &events).starts_with(first));
    assert!(joined(1, &events).ends_with("it pushes on a series"));
    let again = joined(1, &again[1..]);
    assert!(again.starts_with(&format!("\n{first}")), "{again}");
    assert!(again.ends_with("catching and releasing."));
    assert_eq!(again.matches(first).count(), 1);
}

#[test]
fn a_recorded_answer_without_an_end_is_read() {
    let (events, lines) = read_all(&mut asked_wire(), recorded!("lost"));
    assert!(lines.is_empty());
    let problem = Problem::Offline;
    let turn = Some(TurnId(1));
    let waiting = PartnerEvent::Waiting {
        turn,
        problem: problem.clone(),
    };
    let (answer, end) = events.split_at(events.len() - 3);
    assert!(joined(1, answer).ends_with("steel coiled t"));
    assert_eq!(
        end,
        [
            waiting.clone(),
            waiting,
            PartnerEvent::Failed { turn, problem }
        ]
    );
}

#[test]
fn recorded_failures_are_named() {
    let waiting = |turn| PartnerEvent::Waiting {
        turn,
        problem: Problem::Offline,
    };
    let no_such_model = "There's an issue with the selected model (no-such-model). \
                         It may not exist or you may not have access to it.";
    // Whether the service or the connection is slow cannot be known, so the
    // question may not be asked again and again.
    let no_response = "API Error: No response from API (waited 19s, then 19s on the retry). \
                       If a proxy or gateway on your network holds responses until they \
                       complete, raise API_TIMEOUT_MS or CLAUDE_STREAM_FIRST_BYTE_TIMEOUT_MS \
                       to wait longer.";
    let timed_out = "Request timed out. If the API is slow to answer, or a proxy or gateway \
                     holds responses, set API_TIMEOUT_MS above 20000.";
    for (recording, waits, problem) in [
        (recorded!("offline"), 2, Problem::Offline),
        (
            recorded!("no_response"),
            0,
            Problem::Other(no_response.into()),
        ),
        (recorded!("timed_out"), 2, Problem::Other(timed_out.into())),
        (recorded!("signed_out"), 0, Problem::SignedOut),
        (
            recorded!("no_such_model"),
            0,
            Problem::Unavailable(no_such_model.into()),
        ),
    ] {
        let mut opened = Wire::default();
        opened.open(&opening().message);
        for (mut wire, turn) in [(opened, None), (asked_wire(), Some(TurnId(1)))] {
            let mut events = vec![waiting(turn); waits];
            events.push(PartnerEvent::Failed {
                turn,
                problem: problem.clone(),
            });
            assert_eq!(read_all(&mut wire, recording.clone()), (events, vec![]));
        }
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
        ("server_error", None, "API Error", Problem::Busy),
        ("overloaded", None, "Overloaded", Problem::Busy),
        // A version that does not name the cause apart.
        (
            "server_error",
            None,
            "API Error: Connection refused",
            Problem::Offline,
        ),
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
            "invalid_request",
            None,
            "Context limit reached · /compact to continue",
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
    wire.open(&opening().message);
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
    assert_eq!(wire.ended(Problem::Stopped), None);
}

#[test]
fn the_end_of_the_program_is_told_once() {
    let mut wire = asked_wire();
    let failed = PartnerEvent::Failed {
        turn: None,
        problem: Problem::Stopped,
    };
    assert_eq!(wire.ended(Problem::Stopped), Some(failed));
    assert_eq!(wire.ended(Problem::Stopped), None);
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
    wire.open(&opening().message);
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
fn a_large_opening_may_take_longer() {
    let mut opening = opening();
    assert_eq!(answer_wait(&opening.message), ANSWER_WAIT);
    // `PATIENCE` of the talk, and the second that Claude Code takes off.
    assert!(ANSWER_WAIT >= Duration::from_secs(30 + 1));
    opening
        .message
        .parts
        .push(MessagePart::Picture(Arc::new(Picture {
            png: vec![0; 3 * SLOW_CONNECTION],
            width: 1200,
            height: 900,
        })));
    assert_eq!(
        answer_wait(&opening.message),
        ANSWER_WAIT + Duration::from_secs(4)
    );

    // A slow line: 3 MB at 64 KB a second.
    let sent = 3 * 1024 * 1024;
    opening.message.parts = vec![MessagePart::Text("x".repeat(sent))];
    assert!(answer_wait(&opening.message) > ANSWER_WAIT + Duration::from_secs(sent as u64 / 65536));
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

#[test]
fn find_looks_beside_the_path() {
    let home = tempfile::tempdir().expect("a temporary folder");
    let program = home
        .path()
        .join(".local/bin")
        .join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    std::fs::create_dir_all(program.parent().expect("it is in a folder"))
        .expect("the folder is made");
    std::fs::write(&program, "").expect("the file is written");
    assert_eq!(
        find_in(Some(OsStr::new("")), home.path()),
        Some(program.clone())
    );
    assert_eq!(find_in(None, home.path()), Some(program));
}

#[test]
fn what_stands_beside_claude_is_on_its_path() {
    let path_given = |path: &[&str]| {
        let path = std::env::join_paths(path).expect("no separator in it");
        let command = command_for(Path::new("/tools/bin/claude"), Some(path));
        command
            .get_envs()
            .find(|(name, _)| *name == "PATH")
            .and_then(|(_, path)| Some(std::env::split_paths(path?).collect::<Vec<_>>()))
    };
    assert_eq!(
        path_given(&["/usr/bin", "/bin"]),
        Some(
            ["/usr/bin", "/bin", "/tools/bin"]
                .map(PathBuf::from)
                .to_vec()
        )
    );
    assert_eq!(path_given(&["/tools/bin", "/usr/bin"]), None);
}

#[test]
fn sign_in_runs_login() {
    let task = sign_in_task(Path::new("/opt/bin/claude"));
    assert_eq!(task.command.as_deref(), Some("/opt/bin/claude"));
    assert_eq!(task.args, ["auth", "login"]);
    assert!(task.use_new_terminal && task.allow_concurrent_runs);
    assert_eq!(
        task.env.get("ANTHROPIC_API_KEY").map(String::as_str),
        Some("")
    );
}

#[cfg(unix)]
#[test]
fn the_working_folder_cannot_be_a_link_into_a_personal_folder() {
    let temp = tempfile::tempdir().expect("a temporary folder");
    let home = temp.path().join("somebody");
    let other = home.join("empty");
    std::fs::create_dir_all(&other).expect("a folder");
    let link = temp.path().join("suzuri-voice");
    std::os::unix::fs::symlink(&other, &link).expect("a link");
    let folder = empty_folder(Some(temp.path().to_path_buf()), &home).expect("a folder");
    let real = folder.path.canonicalize().expect("a real folder");
    assert!(!real.starts_with(home));
}
#[test]
fn the_folder_is_empty_and_has_no_name() {
    let parent = tempfile::tempdir().expect("a temporary folder");
    let home = Path::new("/home/somebody");
    let fixed = parent.path().join("suzuri-voice");
    let folder = |parent: Option<&Path>| {
        let folder = empty_folder(parent.map(Path::to_path_buf), home).expect("a folder");
        let mut entries = std::fs::read_dir(&folder.path).expect("the folder can be read");
        assert!(entries.next().is_none());
        assert!(!folder.path.to_string_lossy().contains("somebody"));
        folder
    };

    assert_eq!(folder(Some(parent.path())).path, fixed);
    // It stays, and serves again.
    assert_eq!(folder(Some(parent.path())).path, fixed);

    std::fs::write(fixed.join("left.txt"), "").expect("the file is written");
    let temporary = folder(Some(parent.path()));
    assert_ne!(temporary.path, fixed);
    let path = temporary.path.clone();
    drop(temporary);
    assert!(!path.exists());

    let named = parent.path().join("somebody");
    assert!(!folder(Some(&named)).path.starts_with(&named));
    assert!(!named.exists());
    folder(None);
}

#[test]
fn the_version_is_read() {
    for (line, version) in [
        ("2.1.248 (Claude Code)", Some([2, 1, 248])),
        ("claude 10.20.30-beta.2", Some([10, 20, 30])),
        ("2.1", None),
        ("", None),
    ] {
        assert_eq!(version_in(line), version, "{line}");
    }
}

#[cfg(unix)]
mod running {
    use super::*;
    use gpui::TestAppContext;
    use pretty_assertions::assert_eq;

    use crate::program::tests::is_gone_within;

    /// Answers the opening. `$NOTES` is a file for what the test asks about.
    const START: &str = r#"
        say() { printf '%s\n' "$1"; }
        text() {
            say '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"'"$1"'"}}}'
        }
        result() { say '{"type":"result","subtype":"success","is_error":false,"result":""}'; }
        read -r opening
        result
    "#;

    /// Answers when only the version is asked.
    const IS_NEW_ENOUGH: &str = "[ \"$1\" = --version ] && echo '2.1.248 (Claude Code)' && exit";

    struct Stage {
        partner: Box<dyn Partner>,
        events: PartnerEvents,
        notes: PathBuf,
        folder: PathBuf,
        _temporary: TempDir,
    }

    /// A session in which a script stands in for Claude Code.
    fn stage(script: &str, cx: &mut TestAppContext) -> Stage {
        stage_with(IS_NEW_ENOUGH, script, cx)
    }

    /// `version` runs before the script, also when only that is asked.
    fn stage_with(version: &str, script: &str, cx: &mut TestAppContext) -> Stage {
        cx.executor().allow_parking();
        let temporary = tempfile::tempdir().expect("a temporary folder");
        let (notes, file) = (
            temporary.path().join("notes"),
            temporary.path().join("claude"),
        );
        let script = format!("{version}\n{script}");
        std::fs::write(&file, script).expect("the script is written");
        let folder = empty_folder(
            Some(temporary.path().to_path_buf()),
            Path::new("/home/somebody"),
        )
        .expect("a folder");
        let folder_path = folder.path.clone();

        let mut command = Command::new("/bin/sh");
        command
            .arg(&file)
            .env("NOTES", &notes)
            .env("ANTHROPIC_API_KEY", "made up")
            .env("ANTHROPIC_CUSTOM_HEADERS", "made up")
            .env("CLAUDECODE", "1")
            .env("CLAUDE_CONFIG_DIR", "/config");
        let (partner, events) =
            cx.update(|cx| open_with(Some(command), Ok(folder), "opus", opening(), cx));
        Stage {
            partner,
            events,
            notes,
            folder: folder_path,
            _temporary: temporary,
        }
    }

    impl Stage {
        async fn next(&mut self) -> Option<PartnerEvent> {
            self.events.next().await
        }

        fn noted(&self) -> String {
            std::fs::read_to_string(&self.notes).expect("the script has written")
        }

        fn noted_id(&self) -> u32 {
            self.noted()
                .trim()
                .parse()
                .expect("the script wrote its id")
        }
    }

    fn stopped() -> PartnerEvent {
        PartnerEvent::Failed {
            turn: None,
            problem: Problem::Stopped,
        }
    }

    #[gpui::test]
    async fn it_opens_and_answers(cx: &mut TestAppContext) {
        let script = format!("{START} while read -r line; do text 'It cancels.'; result; done");
        let mut stage = stage(&script, cx);
        stage.partner.ask(TurnId(1), message("Why?"));
        assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
        assert_eq!(stage.next().await, Some(text(1, "It cancels.")));
        assert_eq!(stage.next().await, Some(done(1)));

        stage.partner.ask(TurnId(2), message("Again?"));
        assert_eq!(stage.next().await, Some(text(2, "It cancels.")));
        assert_eq!(stage.next().await, Some(done(2)));
    }

    #[gpui::test]
    async fn the_note_goes_through_stdin(cx: &mut TestAppContext) {
        let script = format!(
            r#"printf '%s\n' "$@" > "$NOTES" {START} printf 'READ %s\n' "$opening" >> "$NOTES"; read -r line; result"#
        );
        let mut stage = stage(&script, cx);
        assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
        stage.partner.ask(TurnId(1), message("Why?"));
        assert_eq!(stage.next().await, Some(done(1)));

        let noted = stage.noted();
        let (arguments, read) = noted.split_once("READ ").expect("both have been written");
        assert!(arguments.contains("Answer in one sentence."));
        assert!(!arguments.contains("# Beams"));
        assert!(read.contains("# Beams"));
    }

    #[gpui::test]
    async fn the_environment_is_clean(cx: &mut TestAppContext) {
        // The shell sets PWD by itself, so on Linux look at what it was given.
        let script = format!(
            r#"if [ -r /proc/$$/environ ]; then tr '\000' '\n' < /proc/$$/environ; else env; fi > "$NOTES" {START} read -r line"#
        );
        let mut stage = stage(&script, cx);
        assert_eq!(stage.next().await, Some(PartnerEvent::Ready));

        let noted = stage.noted();
        let folder = format!("PWD={}", stage.folder.display());
        let has = |line: &str| noted.lines().any(|noted| noted == line);
        assert!(!noted.contains("ANTHROPIC_"));
        assert!(!noted.contains("CLAUDECODE"));
        assert!(has("CLAUDE_CONFIG_DIR=/config"));
        assert!(has("CLAUDE_CODE_MAX_RETRIES=2"));
        assert!(has("DISABLE_AUTO_COMPACT=1"));
        assert!(has("API_TIMEOUT_MS=31000"));
        assert!(has(&folder));
    }

    #[gpui::test]
    async fn a_program_that_ends_is_reported_once(cx: &mut TestAppContext) {
        let script = format!("{START} read -r line; text 'It'; exit 1");
        let mut stage = stage(&script, cx);
        stage.partner.ask(TurnId(1), message("Why?"));
        assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
        assert_eq!(stage.next().await, Some(text(1, "It")));
        assert_eq!(stage.next().await, Some(stopped()));

        stage.partner.stop();
        stage.partner.ask(TurnId(2), message("Why?"));
        drop(stage.partner);
        assert_eq!(stage.events.next().await, None);
    }

    #[gpui::test]
    async fn a_program_that_is_too_old_gets_nothing_of_the_note(cx: &mut TestAppContext) {
        let failed = |problem| {
            Some(PartnerEvent::Failed {
                turn: None,
                problem,
            })
        };
        for (version, problem) in [
            ("echo '2.1.247 (Claude Code)'", Problem::TooOld),
            ("echo hello", Problem::Unusable),
            ("exit 3", Problem::Unusable),
        ] {
            // It answers so late that the note would have been read by then.
            let version = format!(
                "[ \"$1\" = --version ] && {{ until [ -s \"$NOTES\" ]; do sleep 0.01; done; \
                 sleep 0.2; {version}; exit; }}"
            );
            let script = r#"echo started > "$NOTES"
                while read -r line; do echo "$line" >> "$NOTES"; done"#;
            let mut stage = stage_with(&version, script, cx);
            stage.partner.ask(TurnId(1), message("Why?"));
            assert_eq!(stage.next().await, failed(problem), "{version}");
            assert_eq!(stage.noted(), "started\n");
        }

        // One that does not know our arguments.
        let mut stage = stage("echo \"error: unknown option '--effort'\" >&2; exit 1", cx);
        assert_eq!(stage.next().await, failed(Problem::Unusable));
    }

    #[gpui::test]
    async fn what_stands_beside_claude_is_there_for_its_version_too(cx: &mut TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;

        cx.executor().allow_parking();
        let tools = tempfile::tempdir().expect("a temporary folder");
        let write = |name: &str, script: &str| {
            let path = tools.path().join(name);
            std::fs::write(&path, script).expect("the script is written");
            let may_run = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&path, may_run).expect("it may run");
            path
        };
        write("made-up-node", "#!/bin/sh\nexec /bin/sh \"$@\"\n");
        let claude =
            format!("#!/usr/bin/env made-up-node\n{IS_NEW_ENOUGH}\n{START} read -r line; result");
        let command = command_for(&write("claude", &claude), std::env::var_os("PATH"));
        let folder = empty_folder(
            Some(tools.path().to_path_buf()),
            Path::new("/home/somebody"),
        );
        let (mut partner, mut events) =
            cx.update(|cx| open_with(Some(command), folder, "opus", opening(), cx));
        assert_eq!(events.next().await, Some(PartnerEvent::Ready));
        partner.ask(TurnId(1), message("Why?"));
        assert_eq!(events.next().await, Some(done(1)));
    }

    #[gpui::test]
    async fn a_broken_byte_ends_nothing(cx: &mut TestAppContext) {
        // Both pipes get one, and stderr then more than a pipe holds.
        let script = format!(
            r#"
            printf 'oh \377\n' >&2
            count=0
            while [ $count -lt 3000 ]; do
                echo 'a line that is as long as a line of a warning often is' >&2
                count=$((count + 1))
            done
            {START}
            read -r line
            printf 'oh \377\n'
            text "$(printf 'It \377')"
            text ' cancels.'
            result
            read -r line"#
        );
        let mut stage = stage(&script, cx);
        assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
        stage.partner.ask(TurnId(1), message("Why?"));
        assert_eq!(stage.next().await, Some(text(1, "It \u{fffd}")));
        assert_eq!(stage.next().await, Some(text(1, " cancels.")));
        assert_eq!(stage.next().await, Some(done(1)));
    }

    #[gpui::test]
    async fn a_stopped_session_goes_on(cx: &mut TestAppContext) {
        let script = format!(
            r#"{START}
            while read -r line; do
                case "$line" in
                    *interrupt*) result ;;
                    *Again*) text 'Yes.'; result ;;
                    *) text 'It' ;;
                esac
            done"#
        );
        let mut stage = stage(&script, cx);
        stage.partner.ask(TurnId(1), message("Why?"));
        assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
        assert_eq!(stage.next().await, Some(text(1, "It")));

        stage.partner.stop();
        stage.partner.ask(TurnId(2), message("Again?"));
        assert_eq!(stage.next().await, Some(text(2, "Yes.")));
        assert_eq!(stage.next().await, Some(done(2)));

        cx.executor().advance_clock(STOP_WAIT * 2);
        cx.run_until_parked();
        assert!(stage.events.try_recv().is_err());
    }

    #[gpui::test]
    async fn an_unanswered_stop_ends_the_session(cx: &mut TestAppContext) {
        let script = format!(
            r#"echo $$ > "$NOTES" {START} read -r line; text 'It'; while read -r line; do :; done"#
        );
        let mut stage = stage(&script, cx);
        stage.partner.ask(TurnId(1), message("Why?"));
        assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
        assert_eq!(stage.next().await, Some(text(1, "It")));

        stage.partner.stop();
        cx.executor().advance_clock(STOP_WAIT / 2);
        cx.run_until_parked();
        assert!(stage.events.try_recv().is_err());

        cx.executor().advance_clock(STOP_WAIT);
        assert_eq!(stage.next().await, Some(stopped()));
        assert!(is_gone_within(stage.noted_id(), STOP_WAIT));
    }

    #[gpui::test]
    async fn dropping_it_ends_the_program(cx: &mut TestAppContext) {
        let script = format!(r#"echo $$ > "$NOTES" {START} sleep 60"#);
        let mut stage = stage(&script, cx);
        assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
        let id = stage.noted_id();
        assert!(!is_gone_within(id, Duration::ZERO));

        drop(stage.partner);
        assert!(is_gone_within(id, STOP_WAIT));
    }

    #[gpui::test]
    async fn no_program_is_not_installed(cx: &mut TestAppContext) {
        let folder = || empty_folder(None, Path::new("/home/somebody"));
        let not_installed = PartnerEvent::Failed {
            turn: None,
            problem: Problem::NotInstalled,
        };
        for command in [None, Some(Command::new("/no/such/claude"))] {
            let (mut partner, mut events) =
                cx.update(|cx| open_with(command, folder(), "opus", opening(), cx));
            assert_eq!(events.next().await.as_ref(), Some(&not_installed));
            partner.ask(TurnId(1), message("Why?"));
            partner.stop();
        }
    }
}
