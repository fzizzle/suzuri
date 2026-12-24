use settings::{Settings, ShowProgrammingCommands};

#[derive(Clone, Debug, PartialEq)]
pub struct CommandPaletteSettings {
    pub use_command_history: bool,
    // SUZURI: see `everyday_words`.
    pub show_programming_commands: ShowProgrammingCommands,
}

impl Settings for CommandPaletteSettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        Self {
            use_command_history: content
                .command_palette
                .as_ref()
                .and_then(|settings| settings.use_command_history)
                .expect("missing default for command_palette.use_command_history"),
            show_programming_commands: content
                .command_palette
                .as_ref()
                .and_then(|settings| settings.show_programming_commands)
                .unwrap_or_default(),
        }
    }
}
