//! Host-side adapter. Retain the cursor when a non-blocking writer would block.
use fmp4_kit::Parts;
use std::io::{self, ErrorKind, IoSlice, Write};

/// Bound the descriptor array independently of the number of media samples.
pub fn drain(writer: &mut impl Write, parts: &mut Parts<'_>) -> io::Result<()> {
    let mut batch = [IoSlice::new(&[]); 32];
    while parts.remaining() != 0 {
        let mut used = 0;
        let mut offered = 0;
        for (slot, data) in batch.iter_mut().zip(parts.chunks()) {
            *slot = IoSlice::new(data);
            offered += data.len();
            used += 1;
        }
        match writer.write_vectored(&batch[..used]) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) if n > offered => return Err(ErrorKind::InvalidData.into()),
            Ok(n) => parts.advance(n).map_err(|_| ErrorKind::InvalidData)?,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
