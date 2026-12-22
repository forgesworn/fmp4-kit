# fmp4-kit

A standalone ForgeSworn library for writing and reading fragmented MP4 from
encoded H.264, HEVC or AV1 with AAC-LC or Opus audio. MIT © 2026 TheCryptoDonkey.

The Rust crate uses `no_std`, forbids unsafe code and has no third-party
dependencies, including build and test dependencies. Its default `alloc`
feature adds owned output. Disable it to work entirely in caller storage.

## Using the source release

With Rust 1.94 or later, add the tagged source to your Cargo manifest.

```toml
[dependencies]
fmp4-kit = "0.3"
# Or pin the tagged source release directly:
# fmp4-kit = { git = "https://github.com/forgesworn/fmp4-kit.git", tag = "v0.3.0" }
```

Set `default-features = false` in the dependency for caller-owned storage only.
Commit your application's Cargo.lock to pin the resolved revision.

For 48 kHz mono or stereo Opus, use `Init::with_opus` and the standard
audio run. It writes a family-zero `dOps` box with zero pre-skip and gain.
Use only for packets that already match that timing. It does not encode,
resample or parse the audio. The edited recording mode is specific to AAC.

## Writing a part

The encoder or muxer supplies the clock, duration and sync flag of each sample.
Prepare `Init` once per codec configuration. Then prepare a `Fragment` for each
part, with at most one non-empty run per track.

```rust
use fmp4_kit::{Aac, AudioMode, Error, Fragment, Init, Presentation, Sample, Track, TrackRun};

fn write_audio<'a>(
    raw_aac: &[u8],
    init_buffer: &'a mut [u8],
    part_buffer: &'a mut [u8],
) -> Result<(&'a [u8], &'a [u8]), Error> {
    let audio = Aac::new(48_000, 2)?;
    let init = Init::new(None, Some(audio), Presentation::Recording { duration_ms: 0 })?;
    let frames = [Sample { duration: 1024, cts: 0, sync: true, data: raw_aac }];
    let runs = [TrackRun { track: Track::Audio, base_time: 0, samples: &frames }];
    let fragment = Fragment::new(1, &runs, AudioMode::Standard)?;
    Ok((init.write_into(init_buffer)?, fragment.write_into(part_buffer)?))
}
# let mut i = [0; 1024];
# let mut p = [0; 256];
# let (init, part) = write_audio(&[1, 2, 3], &mut i, &mut p)?;
# assert_eq!(&init[4..8], b"ftyp");
# assert_eq!(&part[4..8], b"moof");
# Ok::<(), Error>(())
```

- `encoded_len()` gives the complete length. A short buffer is refused before
  any bytes are changed. `to_vec()` uses one exact reservation with `alloc`.
- `write_into()` writes the header once and copies each payload once.
- `write_header()` writes only the `moof` and `mdat` prefix. Send the returned
  bytes followed by `payloads()` in order. Keep the samples alive until the
  consumer is finished. Handling partial writes and backpressure belongs to the
  transport.
- With `alloc`, `header_vec()` owns just that prefix. A live queue can move
  the original sample buffers behind it in run order, release the borrowed
  descriptors and share the complete fragment across viewers.

### Handling a short write

Use `let mut pending = fragment.parts(&mut header)?;` to assemble the header
once. Take a bounded number of slices from `pending.chunks()`, write them in
order, then call `pending.advance(accepted_bytes)?`. Discard the temporary slice
descriptors after each write. Keep the cursor on a would-block result and
resume on the same stream. Stop when `pending.remaining() == 0`. A failed
connection needs the host's recovery policy.

The [native example](examples/send.rs) and its [writer](examples/support/vectored.rs)
use at most 32 descriptors. The cursor borrows the original payloads without
assembling a contiguous copy. A transport, kernel or TLS layer can still copy
data. Retaining samples for slow consumers also needs a bounded queue in the
host. Use `write_into` to reuse a single buffer when the sink needs contiguous
data. Choose the path using measurements for the intended transport.

### Mixed audio and video

For an ordinary live part with video first, `mixed_header` takes two non-empty
slices in the producer's own frame format. With `alloc` enabled, it writes
the prefix while visiting each frame once, without staging a descriptor
array. It returns the header and full fragment length. Keep the payload
buffers in video then audio order. Use `Fragment` for edited recordings,
other track orders and caller-owned output.

```rust
# #[cfg(feature = "alloc")]
# {
use fmp4_kit::{mixed_header, Sample};

struct Frame { ticks: u32, key: bool, bytes: Vec<u8> }
let video = [Frame { ticks: 3000, key: true, bytes: vec![1, 2] }];
let audio = [Frame { ticks: 1024, key: true, bytes: vec![3] }];
let (header, total) = mixed_header(1, 90000, &video, 48000, &audio, |f| Sample {
    duration: f.ticks, sync: f.key, cts: 0, data: &f.bytes,
})?;
assert_eq!(header.len() + 3, total);
# }
# Ok::<(), fmp4_kit::Error>(())
```

If small AAC units use too many buffers for the sink, give
`fragment.parts_with_packed_audio(&mut scratch)?` at least
`fragment.packed_audio_len()` bytes. Use the same `chunks()` and `advance()`
loop. The writer copies the AAC into scratch and keeps the video borrowed.
For audio first, the AAC follows the header in the same slice. For video first,
the AAC occupies one final slice. Track order and sample timing stay intact.

For the [mixed comparison](COMPARISON.md#mixed-audio-and-video), six video
samples and ten AAC units produce 66,116 bytes in every mode.

| Method | Caller buffer | Media copied at assembly | Non-empty slices |
| --- | ---: | ---: | ---: |
| `parts` | 416 B | 0 B | 17 |
| `parts_with_packed_audio` | 3,616 B | 3,200 B | 8 |
| `write_into` | 66,116 B | 65,700 B | 1 |

A sink taking eight slices per call can accept the packed example in one
call if it has space. This is an explicit choice. The fastest path depends
on the sink and backpressure. Retained contiguous output still needs
`write_into` or `to_vec`. Budget storage per outstanding part.

## Supported profile

| Stream | Input and timing |
| --- | --- |
| AVC, track 1 | One SPS and one PPS, four-byte NAL lengths, 90 kHz, signed composition offsets |
| HEVC, track 1 | `hvc1` or `hev1` with `hvcC` via `Init::with_tracks`, four-byte NAL lengths, 90 kHz |
| AV1, track 1 | `av01` with `av1C` via `Init::with_tracks`, Temporal-Delimiter-stripped OBUs, 90 kHz |
| AAC-LC, track 2 | Raw 1024-frame access units, mono or stereo, indexed rates from 7350 through 64000 Hz |
| Indexed AAC pass-through | `Aac::from_indexed` preserves two-byte signalling for hosts with their own codec policy, including 88.2 and 96 kHz. The legacy sample entry saturates at 65535 Hz. The media clock stays exact. |
| Live | AVC with optional AAC. For Sapflow audio-only HLS use the zero-duration recording header |
| Recording | Millisecond movie duration, fixed-width time fields |
| Edited recording | 48 kHz mono with optional AVC. Edits use a 720 kHz movie clock and track-local media times. Pair with roll signalling and shorten only a confirmed final AAC unit |

The caller supplies valid codec data, matching track declarations, coherent
timestamps, measured edits and finality. This writer checks field widths, run
topology, supported configuration and storage bounds. Use the same track set,
configuration and edit count when rewriting a header in place. Empty runs are
ignored. A fragment with no samples, duplicate non-empty tracks, a box over
32 bits or a track offset over signed 32 bits returns an error. Use
`Fragment::empty(sequence)` explicitly for Sapflow-compatible empty parts.

This release excludes arbitrary tracks, codecs beyond this
profile, encryption, playlist policy, recording recovery and
I/O. The design follows the [ISO BMFF byte stream structure](https://www.w3.org/TR/mse-byte-stream-format-isobmff/)
and targets Sapflow's emitted bytes. Full conformance and device acceptance
remain open.

## Reading parts and initialisation segments

The `read` module parses `ftyp` + `moov` initialisation segments and `moof` +
`mdat` fragments without heap allocation or `alloc` (`parse_init`,
`parse_init_prefix`, `parse_fragment`, `parse_fragment_prefix`). All returned
metadata and sample slices borrow directly from the caller's buffer.

Bounds enforced before returning or iterating: box nesting depth (`MAX_BOX_DEPTH`
8), container child count (`MAX_BOXES_PER_CONTAINER` 128), init window
(`MAX_INIT_BYTES` 256 KiB), fragment size (`MAX_FRAGMENT_BYTES` 64 MiB), tracks
(`MAX_TRACKS` 16), track fragments (`MAX_TRAFS` 16), track runs
(`MAX_TRUNS_PER_TRAF` 8), samples per run (`MAX_SAMPLES_PER_TRUN` 65,536) and
`avcC` parameter sets (`MAX_AVCC_PARAM_SETS` 32). `ParsedFragment::sample_slices`
validates every offset and sample length against `mdat` before yielding slices.

```rust
use fmp4_kit::read::{TrackCodec, parse_fragment, parse_init};
use fmp4_kit::{Aac, AudioMode, Fragment, Init, Presentation, Sample, Track, TrackRun};

let audio = Aac::new(48_000, 2)?;
let mut init_buf = [0u8; 1024];
let init_bytes = Init::new(None, Some(audio), Presentation::Live)?.write_into(&mut init_buf)?;
let parsed_init = parse_init(init_bytes)?;
let track = parsed_init.track(Track::Audio as u32).unwrap();
assert!(matches!(track.codec, TrackCodec::Aac(_)));

let frames = [Sample { duration: 1024, cts: 0, sync: true, data: &[1, 2, 3] }];
let runs = [TrackRun { track: Track::Audio, base_time: 0, samples: &frames }];
let mut frag_buf = [0u8; 256];
let frag_bytes = Fragment::new(1, &runs, AudioMode::Standard)?.write_into(&mut frag_buf)?;
let parsed_frag = parse_fragment(frag_bytes)?;
let traf = parsed_frag.track(Track::Audio as u32).unwrap();
let trun = traf.truns().next().unwrap();
let (sample, payload) = parsed_frag.sample_slices(traf, trun, None)?.next().unwrap();
assert_eq!(sample.duration, Some(1024));
assert_eq!(payload, &[1, 2, 3]);
# Ok::<(), fmp4_kit::Error>(())
```

## Checks

```sh
cargo test --locked --offline
cargo test --locked --offline --no-default-features
cargo clippy --locked --offline --all-targets -- -D warnings
cargo clippy --locked --offline --all-targets --no-default-features -- -D warnings
cargo fmt --all --check
cargo run --offline --locked --no-default-features --example send
python3 -B scripts/check-targets.py --installed
```

See [target coverage and build commands](PORTABILITY.md).

The optional [comparison](COMPARISON.md) builds a separate executable against
a sibling Sapflow checkout. See [M4 results](comparison/M4.md) for separate
CPU, throughput and per-part latency measurements. The kit still has no
third-party dependencies. The measurements record the Sapflow revisions used for each comparison.
