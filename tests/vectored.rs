//! Native host adapter tests. Every transport error leaves valid progress.
#[path = "../examples/support/vectored.rs"]
mod vectored;
use fmp4_kit::{AudioMode, Fragment, Sample, Track, TrackRun};
use std::io::{self, ErrorKind, IoSlice, Write};

#[derive(Default)]
struct Writer {
    data: Vec<u8>,
    step: usize,
}

impl Write for Writer {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        unreachable!()
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn write_vectored(&mut self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
        assert!(!bufs.is_empty() && bufs.len() <= 32);
        let n = bufs.iter().map(|b| b.len()).sum::<usize>();
        self.step += 1;
        let accepted = match self.step {
            1 => return Err(ErrorKind::Interrupted.into()),
            2 => bufs[0].len() + 2,
            3 => return Err(ErrorKind::WouldBlock.into()),
            4 => return Ok(0),
            5 => return Ok(n + 1),
            6 => return Err(ErrorKind::BrokenPipe.into()),
            _ => n.min(41),
        };
        self.data
            .extend(bufs.iter().flat_map(|b| b.iter()).take(accepted));
        Ok(accepted)
    }
}

#[test]
fn bounded_batches_can_resume_after_backpressure() {
    let samples = [Sample {
        duration: 1024,
        cts: 0,
        sync: true,
        data: &[1, 2, 3],
    }; 100];
    let runs = [TrackRun {
        track: Track::Audio,
        base_time: 0,
        samples: &samples,
    }];
    let f = Fragment::new(7, &runs, AudioMode::Standard).unwrap();
    let mut header = [0; 2048];
    let mut parts = f.parts(&mut header).unwrap();
    let mut w = Writer::default();
    for error in [
        ErrorKind::WouldBlock,
        ErrorKind::WriteZero,
        ErrorKind::InvalidData,
        ErrorKind::BrokenPipe,
    ] {
        assert_eq!(
            vectored::drain(&mut w, &mut parts).unwrap_err().kind(),
            error
        );
        assert_eq!(w.data.len(), f.header_len() + 2);
        assert_eq!(parts.remaining(), 298);
    }
    vectored::drain(&mut w, &mut parts).unwrap();
    assert_eq!(parts.remaining(), 0);
    let calls = w.step;
    vectored::drain(&mut w, &mut parts).unwrap();
    assert_eq!(w.step, calls);
    let mut output = [0; 2048];
    assert_eq!(w.data, f.write_into(&mut output).unwrap());
}

#[test]
fn packing_keeps_a_mixed_part_within_eight_buffers() {
    // Model a sink which accepts at most eight buffers in a single call.
    #[derive(Default)]
    struct Limited {
        data: Vec<u8>,
        calls: usize,
    }
    impl Write for Limited {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            unreachable!()
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn write_vectored(&mut self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
            self.calls += 1;
            let start = self.data.len();
            for buf in bufs.iter().take(8) {
                self.data.extend_from_slice(buf);
            }
            Ok(self.data.len() - start)
        }
    }
    let mut video = [Sample {
        duration: 3000,
        sync: false,
        cts: -900,
        data: &[1; 8500],
    }; 6];
    video[0].data = &[2; 20_000];
    video[0].sync = true;
    let audio = [Sample {
        duration: 1024,
        sync: true,
        cts: 0,
        data: &[3; 320],
    }; 10];
    let runs = [
        TrackRun {
            track: Track::Video,
            base_time: 900_000,
            samples: &video,
        },
        TrackRun {
            track: Track::Audio,
            base_time: 480_000,
            samples: &audio,
        },
    ];
    let f = Fragment::new(1, &runs, AudioMode::Standard).unwrap();
    assert_eq!(
        (f.header_len(), f.packed_audio_len(), f.encoded_len()),
        (416, 3616, 66116)
    );
    let mut header = [0; 416];
    let mut scratch = [0; 3616];
    let mut full = vec![0; f.encoded_len()];
    let expected = f.write_into(&mut full).unwrap();
    for (mut cursor, buffers, calls) in [
        (f.parts(&mut header).unwrap(), 17, 3),
        (f.parts_with_packed_audio(&mut scratch).unwrap(), 8, 1),
    ] {
        assert_eq!(cursor.chunks().count(), buffers);
        let mut sink = Limited::default();
        vectored::drain(&mut sink, &mut cursor).unwrap();
        assert_eq!(sink.data, expected);
        assert_eq!(sink.calls, calls);
        assert_eq!(cursor.remaining(), 0);
    }
}
