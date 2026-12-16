use crate::{Error, Fragment, Sample, TrackRun};

/// Remaining slices of one MP4 fragment, starting with the header.
///
/// Keep this cursor across short writes. It borrows the header and encoded
/// samples and does not own a socket, allocator or I/O runtime.
#[derive(Clone, Debug)]
pub struct Parts<'a> {
    first: &'a [u8],
    samples: &'a [Sample<'a>],
    runs: &'a [TrackRun<'a>],
    remaining: usize,
}

impl<'a> Parts<'a> {
    /// Total number of bytes still to send.
    pub fn remaining(&self) -> usize {
        self.remaining
    }

    /// Borrow non-empty buffers in wire order without changing the cursor.
    /// Take only as many as the destination can accept in one call.
    pub fn chunks(&self) -> impl Iterator<Item = &'a [u8]> + '_ {
        core::iter::once(self.first)
            .chain(self.samples.iter().map(|s| s.data))
            .chain(self.runs.iter().flat_map(|r| r.samples).map(|s| s.data))
            .filter(|s| !s.is_empty())
    }

    /// Consume exactly the bytes accepted by the destination. Zero is a no-op.
    /// Excess progress returns an error and leaves the cursor untouched.
    pub fn advance(&mut self, mut count: usize) -> Result<(), Error> {
        if count > self.remaining {
            return Err(Error::Progress);
        }
        if count == self.remaining {
            self.remaining = 0;
            self.first = &[];
            self.samples = &[];
            self.runs = &[];
            return Ok(());
        }
        self.remaining -= count;
        while count > self.first.len() {
            count -= self.first.len();
            while self.samples.is_empty() {
                // The preflight total guarantees a later non-empty sample.
                self.samples = self.runs[0].samples;
                self.runs = &self.runs[1..];
            }
            self.first = self.samples[0].data;
            self.samples = &self.samples[1..];
        }
        self.first = &self.first[count..];
        Ok(())
    }
}

impl<'a> Fragment<'a> {
    /// Write only the header and borrow the original media in send order.
    ///
    /// ```
    /// # use fmp4_kit::{Fragment, AudioMode, Sample, TrackRun, Track};
    /// # let samples = [Sample { data: &[1, 2, 3], sync: true, duration: 1024, cts: 0 }];
    /// # let runs = [TrackRun { track: Track::Audio, base_time: 0, samples: &samples }];
    /// # let fragment = Fragment::new(1, &runs, AudioMode::Standard)?;
    /// let mut header = [0; 512];
    /// let mut pending = fragment.parts(&mut header)?;
    /// // The receiver accepted the header and one byte of the first sample.
    /// pending.advance(fragment.header_len() + 1)?;
    /// assert_eq!(pending.chunks().next(), Some(&[2, 3][..]));
    /// # Ok::<(), fmp4_kit::Error>(())
    /// ```
    pub fn parts<'b>(&self, header: &'b mut [u8]) -> Result<Parts<'b>, Error>
    where
        'a: 'b,
    {
        Ok(Parts {
            first: self.write_header(header)?,
            samples: &[],
            runs: self.runs,
            remaining: self.encoded_len(),
        })
    }
}
