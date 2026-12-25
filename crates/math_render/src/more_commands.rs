//! Commands that notes use and RaTeX does not know on its own.
//!
//! Each is defined only when a formula asks for it, so a formula's own
//! `\newcommand` always comes first.

use ratex_parser::macro_expander::MacroDefinition;

/// A command's definition for the parser, if this crate knows it. `name` begins
/// with `\`.
pub(crate) fn definition(name: &str) -> Option<MacroDefinition> {
    let word = name.strip_prefix('\\')?;
    match word {
        "cancelto" => Some(MacroDefinition::Text(
            r"{\htmlStyle{cancelto}{\cancel{#2}}^{#1}}".to_string(),
        )),
        "require" | "label" => Some(MacroDefinition::Function(|expander| {
            expander.consume_arg(None)?;
            Ok(Vec::new())
        })),
        "mbox" => Some(MacroDefinition::Text(r"\text".to_string())),
        "sgn" | "sign" | "sech" | "csch" | "arcsinh" | "arccosh" | "arctanh" | "arccot" | "Tr"
        | "tr" | "rank" | "erf" | "Res" => {
            Some(MacroDefinition::Text(format!(r"\operatorname{{{word}}}")))
        }
        _ => None,
    }
}
