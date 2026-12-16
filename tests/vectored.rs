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
