// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! `to-wav RECORDING OUT.wav`: the sound of any recording HushMic reads, not
//! cleaned, as 16-bit WAV. The test microphone (`wav-mic` in hushmic-usbmic)
//! plays nothing else, and the recordings in tests/fixtures are FLAC.

use hushmic::files::decode::Decoder;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, to] = &args[..] else {
        eprintln!("usage: to-wav RECORDING OUT.wav");
        std::process::exit(1);
    };
    if let Err(e) = convert(from, to) {
        eprintln!("to-wav: {from}: {e}");
        std::process::exit(1);
    }
}

fn convert(from: &str, to: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut sound = Decoder::open(from.as_ref(), None)?;
    let info = sound.info();
    let mut wav = hound::WavWriter::create(
        to,
        hound::WavSpec {
            channels: info.channels.try_into()?,
            sample_rate: info.rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    while let Some(channels) = sound.next_block()? {
        for at in 0..channels[0].len() {
            for channel in &channels {
                // `as` stops at the ends of the range
                wav.write_sample((channel[at] * 32768.0).round() as i16)?;
            }
        }
    }
    Ok(wav.finalize()?)
}
