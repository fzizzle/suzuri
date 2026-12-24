use std::{borrow::Cow, fmt};

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use settings_macros::MergeFrom;

const WHEN_SEVERAL: &str = "when_several";

/// When the bar with the open files is above a pane. In a settings file `true`, `false` or
/// `"when_several"`, as the setting was a boolean first and files that hold one stay valid.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, MergeFrom, strum::VariantArray, strum::VariantNames,
)]
pub enum TabBarVisibility {
    Always,
    #[strum(serialize = "When Several Files Are Open")]
    WhenSeveral,
    Never,
}

impl Serialize for TabBarVisibility {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Always => serializer.serialize_bool(true),
            Self::WhenSeveral => serializer.serialize_str(WHEN_SEVERAL),
            Self::Never => serializer.serialize_bool(false),
        }
    }
}

impl<'de> Deserialize<'de> for TabBarVisibility {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl de::Visitor<'_> for Visitor {
            type Value = TabBarVisibility;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                write!(formatter, "true, false or \"{WHEN_SEVERAL}\"")
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(if value {
                    TabBarVisibility::Always
                } else {
                    TabBarVisibility::Never
                })
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                if value == WHEN_SEVERAL {
                    Ok(TabBarVisibility::WhenSeveral)
                } else {
                    Err(E::invalid_value(de::Unexpected::Str(value), &self))
                }
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

impl JsonSchema for TabBarVisibility {
    fn schema_name() -> Cow<'static, str> {
        "TabBarVisibility".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "oneOf": [
                {
                    "const": true,
                    "description": "Always show the tab bar."
                },
                {
                    "const": WHEN_SEVERAL,
                    "description": "Show the tab bar of a pane while several files are open in it."
                },
                {
                    "const": false,
                    "description": "Never show the tab bar."
                }
            ]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::TabBarSettingsContent;

    #[test]
    fn test_older_settings_files_stay_valid() {
        for (written, visibility) in [
            ("true", TabBarVisibility::Always),
            ("false", TabBarVisibility::Never),
            ("\"when_several\"", TabBarVisibility::WhenSeveral),
        ] {
            let content: TabBarSettingsContent =
                serde_json::from_str(&format!("{{\"show\": {written}}}")).expect("a valid file");
            assert_eq!(content.show, Some(visibility));
            assert_eq!(
                serde_json::to_string(&visibility).expect("a value"),
                written
            );
        }
        assert!(serde_json::from_str::<TabBarVisibility>("\"sometimes\"").is_err());
    }
}
