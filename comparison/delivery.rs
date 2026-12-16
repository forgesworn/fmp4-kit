//! Bounded, connected local socket pair. No listening port or media files.
use super::{AudioMode, Fragment, TrackRun, baseline, black_box, equal, old};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    thread,
    time::{Duration, Instant},
};

#[path = "../examples/support/vectored.rs"]
mod vectored;

#[derive(Clone, Copy, Debug)]
enum Writer {
    Sapflow,
    Reused,
    Vectored,
}

pub(super) fn measure(
    case: &str,
    sap: &[old::TrackRun<'_>],
    kit: &[TrackRun<'_>],
    mode: AudioMode,
) {
    use Writer::*;
    let mut expected = baseline(0, sap, mode).to_vec();
    let size = expected.len();
    let count: u32 = match size {
        0..=4096 => 512,
        4097..=100_000 => 128,
        _ => 32,
    };
    let orders = [
        [Sapflow, Reused, Vectored],
        [Vectored, Reused, Sapflow],
        [Reused, Vectored, Sapflow],
        [Sapflow, Vectored, Reused],
        [Vectored, Sapflow, Reused],
        [Reused, Sapflow, Vectored],
    ];
    let timeout = Some(Duration::from_secs(10));
    let (mut send, mut recv) = UnixStream::pair().unwrap();
    for socket in [&send, &recv] {
        socket.set_read_timeout(timeout).unwrap();
        socket.set_write_timeout(timeout).unwrap();
    }
    // The sequence number is the only changing field in these repeated inputs.
    let mut check = expected.clone();
    check[20..24].copy_from_slice(&count.to_be_bytes());
    equal("sequence position", &baseline(count, sap, mode), &check);
    let warmup = 8;
    let reader = thread::spawn(move || {
        let mut data = vec![0; size];
        for _ in 0..orders.len() * 3 {
            for n in [warmup, count] {
                for seq in 1..=n {
                    expected[20..24].copy_from_slice(&seq.to_be_bytes());
                    recv.read_exact(&mut data).unwrap();
                    equal("socket receipt", &expected, &data);
                }
                recv.write_all(&[1]).unwrap();
            }
        }
        assert_eq!(recv.read(&mut [0]).unwrap(), 0, "unexpected trailing data");
    });
    let mut scratch = vec![0; size];
    let mut header = vec![0; Fragment::new(0, kit, mode).unwrap().header_len()];
    for (round, order) in orders.into_iter().enumerate() {
        for writer in order {
            for n in [warmup, count] {
                let timer = Instant::now();
                for seq in 1..=n {
                    match writer {
                        Sapflow => send
                            .write_all(&baseline(black_box(seq), black_box(sap), black_box(mode)))
                            .unwrap(),
                        Reused => {
                            let f = Fragment::new(black_box(seq), black_box(kit), black_box(mode))
                                .unwrap();
                            send.write_all(f.write_into(&mut scratch).unwrap()).unwrap();
                        }
                        Vectored => {
                            let f = Fragment::new(black_box(seq), black_box(kit), black_box(mode))
                                .unwrap();
                            let mut parts = f.parts(&mut header).unwrap();
                            vectored::drain(&mut send, &mut parts).unwrap();
                        }
                    }
                }
                let mut ack = [0];
                send.read_exact(&mut ack).unwrap();
                let elapsed = timer.elapsed().as_nanos();
                assert_eq!(ack, [1]);
                if n == count {
                    let mean = elapsed / u128::from(n);
                    println!("{case} {size} {n} {round} {writer:?} {mean}");
                }
            }
        }
    }
    drop(send);
    reader.join().unwrap();
}
