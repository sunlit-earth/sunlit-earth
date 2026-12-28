//! Slider and combo box values as the whole numbers settings store.

/// A Slint index as a position in the list it selects from.
///
/// A negative index is one no list has, which is what `get` already answers
/// `None` to, so the conversion needs no separate guard.
pub(crate) fn slider_index(value: i32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

/// A slider's float as the whole number a setting stores.
///
/// Rust's float-to-integer casts saturate, so a value outside the range lands
/// on an end of it rather than wrapping.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the one place a slider value becomes a count"
)]
pub(crate) fn slider_u32(value: f32) -> u32 {
    value as u32
}

/// The same for the one setting that is stored narrower, the day of the year.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the one place a slider value becomes a day of the year"
)]
pub(crate) fn slider_u16(value: f32) -> u16 {
    value as u16
}
