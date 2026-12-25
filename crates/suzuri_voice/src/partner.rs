//! All that goes to the model and comes back.

use gpui::App;

#[cfg(any(test, feature = "test-support"))]
pub use suzuri_claude::partner::FakePartner;
pub use suzuri_claude::partner::{
    Message, MessagePart, Opening, Partner, PartnerEvent, PartnerEvents, Picture, Problem,
    Question, TurnId,
};

use crate::{app_model, claude_code};

/// The most text that goes to Opus. A longer note goes to Sonnet.
pub const FULL_TEXT_LIMIT: usize = 40 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelChoice {
    ClaudeByLength,
    Claude(String),
    App { provider: String, model: String },
}

impl ModelChoice {
    /// Reads the `voice.model` setting.
    pub fn parse(setting: &str) -> Self {
        let setting = setting.trim();
        if setting.is_empty() || setting == "auto" {
            return Self::ClaudeByLength;
        }
        match setting.split_once('/') {
            Some((provider, model)) => Self::App {
                provider: provider.to_string(),
                model: model.to_string(),
            },
            None => Self::Claude(setting.to_string()),
        }
    }

    /// The model to give to Claude Code, or `None` for a model of the app.
    pub fn claude_model(&self, note_bytes: usize) -> Option<&str> {
        match self {
            Self::ClaudeByLength => Some(claude_by_length(note_bytes)),
            Self::Claude(model) => Some(model),
            Self::App { .. } => None,
        }
    }
}

fn claude_by_length(note_bytes: usize) -> &'static str {
    if note_bytes <= FULL_TEXT_LIMIT {
        "opus"
    } else {
        "sonnet"
    }
}

/// Starts a session and sends the opening. Whatever goes wrong comes as an event.
pub fn open(
    choice: &ModelChoice,
    opening: Opening,
    cx: &mut App,
) -> (Box<dyn Partner>, PartnerEvents) {
    match choice {
        ModelChoice::ClaudeByLength => {
            claude_code::open(claude_by_length(opening.note_bytes), opening, cx)
        }
        ModelChoice::Claude(model) => claude_code::open(model, opening, cx),
        ModelChoice::App { provider, model } => app_model::open(provider, model, opening, cx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_setting_is_read() {
        let app = |provider: &str, model: &str| ModelChoice::App {
            provider: provider.into(),
            model: model.into(),
        };
        for (setting, choice) in [
            ("", ModelChoice::ClaudeByLength),
            ("auto", ModelChoice::ClaudeByLength),
            (" auto ", ModelChoice::ClaudeByLength),
            ("opus", ModelChoice::Claude("opus".into())),
            (
                "claude-opus-5-5",
                ModelChoice::Claude("claude-opus-5-5".into()),
            ),
            ("ollama/qwen3:8b", app("ollama", "qwen3:8b")),
            (
                "openrouter/anthropic/claude-x",
                app("openrouter", "anthropic/claude-x"),
            ),
        ] {
            assert_eq!(ModelChoice::parse(setting), choice, "{setting:?}");
        }
    }

    #[test]
    fn the_model_follows_the_size() {
        let by_length = ModelChoice::ClaudeByLength;
        assert_eq!(by_length.claude_model(0), Some("opus"));
        assert_eq!(by_length.claude_model(40 * 1024), Some("opus"));
        assert_eq!(by_length.claude_model(40 * 1024 + 1), Some("sonnet"));

        let fixed = ModelChoice::Claude("haiku".into());
        assert_eq!(fixed.claude_model(0), Some("haiku"));
        assert_eq!(fixed.claude_model(40 * 1024 + 1), Some("haiku"));

        let app = ModelChoice::parse("ollama/qwen3:8b");
        assert_eq!(app.claude_model(0), None);
    }
}
