//! The [word size](crate#word-size) of a device.

use std::ops::RangeInclusive;

use derive_more::Display;

use crate::{Word, field::Domain};

/// A permitted [word size](crate#word-size). (*See [`WordSize::SIZES`]*)
#[derive(Debug, Clone, Copy, Display)]
pub(crate) struct WordSize(u8);

impl WordSize {
    /// The permitted word sizes, in bytes, as an address is at most one [`Word`].
    pub(crate) const SIZES: RangeInclusive<Word> = 1..=(Word::BITS / 8) as Word;

    /// Create a word size of the provided number of bytes, if the number is [permitted](Self::SIZES).
    pub(crate) fn new(size: Word) -> Option<Self> {
        Self::SIZES
            .contains(&size)
            .then(|| Self(u8::try_from(size).expect("expected a valid word size to fit in a byte")))
    }

    /// The word size, in bytes.
    pub(crate) fn bytes(self) -> u8 {
        self.0
    }

    /// Determine whether the word size is a multiple of the provided number of bytes or not.
    pub(crate) fn is_multiple_of(self, bytes: Word) -> bool {
        Word::from(self.bytes()).is_multiple_of(bytes)
    }

    /// An iterator visiting the positions within a word that are multiples of the provided width, in bytes.
    ///
    /// # Panics
    ///
    /// If the provided width is 0.
    pub(crate) fn aligned_positions(self, width: Word) -> impl Iterator<Item = Word> {
        let step = usize::try_from(width).expect("expected the width not to exceed the word size");

        (0..self.bytes().into()).step_by(step)
    }

    /// The field [domain](crate#domain) spanning an entire register of this word size.
    pub(crate) fn domain(self) -> Domain {
        Domain::new(self.bytes() * 8 - 1, 0).expect("expected a word to have at least one bit")
    }

    /// The last address of the [address space](crate#address-space).
    pub(crate) fn last_address(self) -> Word {
        // invariant: a valid word size is at most `Word::BITS / 8` bytes, so the shift is less than `Word::BITS`
        Word::MAX >> (Word::BITS - u32::from(self.bytes()) * 8)
    }
}
