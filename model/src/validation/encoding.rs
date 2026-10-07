//! The encoding of a [`ValidatedModel`] as bytes.

use crc::{CRC_32_ISO_HDLC, Crc};
use thiserror::Error;

use super::ValidatedModel;
use crate::Model;

/// The version of this crate.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The checksum algorithm.
static CHECKSUM: Crc<u32> = Crc::<u32>::new(&CRC_32_ISO_HDLC);

/// Indicates why bytes cannot be [decoded](ValidatedModel::from_bytes).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DecodeError {
    /// Bytes encoded by a different version of this crate, namely the associated version.
    #[error("expected model encoded by version `{VERSION}`, found version `{0}`")]
    Version(String),
    /// Bytes that do not encode a model, or do not match their checksum.
    #[error("expected bytes encoding a model")]
    Encoding(#[from] postcard::Error),
}

impl ValidatedModel {
    /// Decode a validated model from the provided bytes, produced by [`ValidatedModel::to_bytes`]. If the bytes were
    /// encoded by a different version of this crate, do not encode a model, or do not match their checksum, returns an
    /// error.
    ///
    /// *Note: The decoded model is not validated again. Bytes from another origin may encode an invalid model, for
    /// which other methods may panic.*
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        // the encoding of the model may differ between versions, so only the version is decoded at first
        let (version, ..) = postcard::take_from_bytes::<&str>(bytes)?;

        if version != VERSION {
            Err(DecodeError::Version(version.to_string()))?;
        }

        let (.., model) = postcard::from_bytes_crc32::<(&str, Model)>(bytes, CHECKSUM.digest())?;

        Ok(Self { model })
    }

    /// Encode the model as bytes, which can be decoded with [`ValidatedModel::from_bytes`]. The bytes start with the
    /// version of this crate, and end with a checksum. Files containing the bytes have the extension `.model` by
    /// convention.
    pub fn to_bytes(&self) -> Vec<u8> {
        postcard::to_stdvec_crc32(&(VERSION, &self.model), CHECKSUM.digest())
            .expect("expected models to be encodable")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{enumerated_field, peripheral, register, requires, spanned};

    /// In this model, with one entitlement, there is an item of each kind, demonstrating that decoding the bytes of a
    /// validated model produces the same model.
    ///
    /// ```text
    /// foo.A --(1)--> bar.A
    /// ```
    #[test]
    fn bytes() {
        let mut model = Model::new(spanned(4));
        let a = 0;

        let p = model.add_peripheral(peripheral("p", 0x0));
        let r = model.add_register(p, register("r", 0x0));

        let (foo, [foo_a, ..]) = enumerated_field(&mut model, r, "foo", ["A", "B"]);
        let (bar, ..) = enumerated_field(&mut model, r, "bar", ["A", "B"]);

        model[foo]
            .statewise_entitlements
            .insert(foo_a, requires([[(bar, &[a])]]));

        let model = validated(model);

        similar_asserts::assert_eq!(
            expected: Ok(&model),
            found: ValidatedModel::from_bytes(&model.to_bytes()).as_ref(),
            "expected the model decoded from the bytes of a validated model to equal the model",
        );
    }

    /// In this model, `foo` is a peripheral, demonstrating that bytes are only decoded as they were encoded, by the
    /// same version of this crate.
    #[test]
    fn erroneous_bytes() {
        let mut model = Model::new(spanned(4));

        model.add_peripheral(peripheral("foo", 0x0));

        let model = validated(model);
        let bytes = model.to_bytes();

        similar_asserts::assert_eq!(
            expected: Err(DecodeError::Encoding(postcard::Error::DeserializeUnexpectedEnd)),
            found: ValidatedModel::from_bytes(&bytes[..bytes.len() - 1]),
            "expected an error to be produced for bytes that end before the checksum does",
        );

        let name = bytes
            .windows(3)
            .position(|name| name == b"foo")
            .expect("expected the bytes to contain the name of `foo`");
        let mut altered = bytes;
        altered[name] = b'b';

        similar_asserts::assert_eq!(
            expected: Err(DecodeError::Encoding(postcard::Error::DeserializeBadCrc)),
            found: ValidatedModel::from_bytes(&altered),
            "expected an error to be produced for bytes in which the name `foo` is altered to `boo`",
        );

        let foreign = postcard::to_stdvec_crc32(&("0.0.0", &model.model), CHECKSUM.digest())
            .expect("expected models to be encodable");

        similar_asserts::assert_eq!(
            expected: Err(DecodeError::Version("0.0.0".to_string())),
            found: ValidatedModel::from_bytes(&foreign),
            "expected an error to be produced for bytes encoded by version `0.0.0` of this crate",
        );
    }

    /// Validate the provided model, which is expected to be valid.
    fn validated(model: Model) -> ValidatedModel {
        let (validated, ..) = model.validate();

        validated.expect("expected the model to be valid")
    }
}
