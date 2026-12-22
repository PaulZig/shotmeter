//! ShotMeter logic that does not touch hardware: shot detection, peak measurement,
//! dB scaling, WAV/CSV output and form parsing. Tested on a PC with `cargo test`.

pub mod dsp;
pub mod form;
pub mod wav;
