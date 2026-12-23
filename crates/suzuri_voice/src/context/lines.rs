use std::{fmt, str::FromStr};

use anyhow::Context as _;

/// The name of a line of the open note: `42`, or `177a` for one that was added
/// after line 177 while the talk went on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LineLabel {
    number: u32,
    /// 0 for a line that was there at the start, 1 for `a`, 26 for `z`, 27 for `aa`.
    added: u32,
}

impl fmt::Display for LineLabel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.number)?;
        let mut letters = Vec::new();
        let mut rest = self.added;
        while let Some(last) = rest.checked_sub(1) {
            letters.push(char::from(b'a' + (last % 26) as u8));
            rest = last / 26;
        }
        letters
            .iter()
            .rev()
            .try_for_each(|letter| write!(formatter, "{letter}"))
    }
}

impl FromStr for LineLabel {
    type Err = anyhow::Error;

    fn from_str(label: &str) -> Result<Self, Self::Err> {
        let (digits, letters) = label.split_at(
            label
                .find(|character: char| !character.is_ascii_digit())
                .unwrap_or(label.len()),
        );
        let number = digits
            .parse()
            .with_context(|| format!("{label:?} is not the name of a line"))?;
        let added = letters.bytes().try_fold(0u32, |added, letter| {
            anyhow::ensure!(
                letter.is_ascii_alphabetic(),
                "{label:?} is not the name of a line"
            );
            added
                .checked_mul(26)
                .and_then(|added| {
                    added.checked_add(u32::from(letter.to_ascii_lowercase() - b'a') + 1)
                })
                .with_context(|| format!("{label:?} has too many letters"))
        })?;
        Ok(Self { number, added })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_written_and_read_back() {
        for (text, number, added) in [
            ("42", 42, 0),
            ("177a", 177, 1),
            ("177z", 177, 26),
            ("177aa", 177, 27),
            ("177az", 177, 52),
            ("177ba", 177, 53),
            ("0a", 0, 1),
        ] {
            let label = LineLabel { number, added };
            assert_eq!(label.to_string(), text);
            assert_eq!(text.parse::<LineLabel>().expect(text), label);
        }
        assert_eq!(
            LineLabel {
                number: u32::MAX,
                added: u32::MAX
            }
            .to_string()
            .parse::<LineLabel>()
            .expect("the last label"),
            LineLabel {
                number: u32::MAX,
                added: u32::MAX
            }
        );
        assert_eq!(
            "177A".parse::<LineLabel>().expect("a capital letter"),
            "177a".parse::<LineLabel>().expect("a small letter")
        );
        for text in [
            "",
            "a",
            "12-3",
            "1.5",
            "+4",
            " 42",
            "4a2",
            "4é",
            "4294967296",
            "1zzzzzzzz",
        ] {
            assert!(text.parse::<LineLabel>().is_err(), "{text:?} is no label");
        }
    }
}
