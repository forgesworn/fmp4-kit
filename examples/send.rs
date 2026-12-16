//! Write a generated fragment to a standard Rust writer using stack storage.
#[path = "support/vectored.rs"]
mod vectored;
use fmp4_kit::{AudioMode, Fragment, Sample, Track, TrackRun};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let samples = [Sample {
        duration: 1024,
        cts: 0,
        sync: true,
        data: &[1, 2, 3],
    }; 10];
    let runs = [TrackRun {
        track: Track::Audio,
        base_time: 0,
        samples: &samples,
    }];
    let fragment = Fragment::new(1, &runs, AudioMode::Standard)?;
    let mut header = [0; 512];
    let mut parts = fragment.parts(&mut header)?;
    let mut storage = [0; 512];
    let mut output = &mut storage[..];
    vectored::drain(&mut output, &mut parts)?;
    let mut reference = [0; 512];
    assert_eq!(
        fragment.write_into(&mut reference)?,
        &storage[..fragment.encoded_len()]
    );
    Ok(())
}
