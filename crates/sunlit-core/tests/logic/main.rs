//! Tests of plain logic through the public API: no GPU, no engine, no files.
//! `cargo unit` runs them.

mod clock;
mod cloud_haze;
mod color;
mod cube;
mod excursion;
#[expect(
    clippy::cast_precision_loss,
    reason = "the fabricated screen sizes in these tests are small integers"
)]
mod framing;
mod scene_time;
mod sky_lens;
mod sphere;
mod update_feed;
