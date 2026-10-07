use std::str::FromStr;

use derive_more::{AsRef, Deref, Display};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The name of an [item](crate#items), such as `foo`, `_foo`, or `theFoo42`.
///
/// An `XID_Start` character or `_`, followed by any number of `XID_Continue` characters, as defined by
/// [Unicode Standard Annex #31](https://www.unicode.org/reports/tr31/).
#[derive(Debug, Clone, PartialEq, Eq, Hash, AsRef, Deref, Display, Serialize, Deserialize)]
#[as_ref(forward)]
#[deref(forward)]
#[serde(try_from = "String")]
pub struct Identifier(String);

impl Identifier {
    /// The text of the identifier.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Identifier {
    type Error = InvalidIdentifier;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let mut characters = text.chars();
        let is_valid = characters
            .next()
            .is_some_and(|first| first == '_' || unicode_ident::is_xid_start(first))
            && characters.all(unicode_ident::is_xid_continue);

        match is_valid {
            true => Ok(Self(text)),
            false => Err(InvalidIdentifier(text)),
        }
    }
}

impl FromStr for Identifier {
    type Err = InvalidIdentifier;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.to_string().try_into()
    }
}

/// Text without the form of an [`Identifier`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("expected identifier, found `{0}`")]
pub struct InvalidIdentifier(String);

#[cfg(test)]
mod tests {
    use super::{Identifier, InvalidIdentifier};

    #[test]
    fn form() {
        for text in ["foo", "_foo", "theFoo42", "_", "fóo"] {
            similar_asserts::assert_eq!(
                expected: Ok(text.to_string()),
                found: text.parse::<Identifier>().map(|identifier| identifier.to_string()),
                "expected `{text}` to be an identifier",
            );
        }

        for text in ["", "0foo", "foo bar", "foo-bar", "foo::bar"] {
            similar_asserts::assert_eq!(
                expected: Err(InvalidIdentifier(text.to_string())),
                found: text.parse::<Identifier>(),
                "expected `{text}` not to be an identifier",
            );
        }
    }
}
