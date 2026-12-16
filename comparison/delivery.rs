//! Bounded, connected local socket pair. No listening port or media files.
use super::{AudioMode, Fragment, TrackRun, baseline, black_box, candidate, equal, old};
use std::{
    io::{Read, Write},
    net::Shutdown,
    os::{fd::AsFd, unix::net::UnixStream},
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
    Packed,
    Owned,
}

struct Receiver {
    socket: UnixStream,
    expected: Vec<u8>,
    data: Vec<u8>,
}

impl Receiver {
    fn receive(&mut self, seq: u32) {
        self.expected[20..24].copy_from_slice(&seq.to_be_bytes());
        self.socket.read_exact(&mut self.data).unwrap();
        equal("socket receipt", &self.expected, &self.data);
    }

    fn finish(&mut self) {
        assert_eq!(
            self.socket.read(&mut [0]).unwrap(),
            0,
            "unexpected trailing data"
        );
    }
}

// The per-part clock reads are compiled out of the ordinary throughput run.
pub(super) fn measure<const COST: bool>(
    case: &str,
    sap: &[old::TrackRun<'_>],
    kit: &[TrackRun<'_>],
    mode: AudioMode,
    command: &str,
) {
    use Writer::*;
    let inherited = command != "delivery";
    let expected = baseline(0, sap, mode).to_vec();
    let size = expected.len();
    let count: u32 = match size {
        _ if COST => 4096,
        0..=4096 => 512,
        4097..=100_000 => 128,
        _ => 32,
    };
    let writers: &[Writer] = if COST {
        // A fresh child per writer lets the parent measure process CPU.
        match std::env::args().nth(2).as_deref() {
            Some("Sapflow") => &[Sapflow],
            Some("Owned") => &[Owned],
            Some("Reused") => &[Reused],
            Some("Vectored") => &[Vectored],
            Some("Packed") => &[Packed],
            _ => panic!("expected a mixed writer"),
        }
    } else if inherited {
        &[Sapflow, Reused, Vectored, Packed, Owned]
    } else {
        &[Sapflow, Reused, Vectored]
    };
    let rounds = if COST { 1 } else { writers.len() * 2 };
    let batches = writers.len() * rounds;
    let timeout = Some(Duration::from_secs(10));
    // For the buffer comparison Python configures both ends before passing
    // them as standard input/output. No platform socket bindings in the kit.
    let (mut send, recv) = if inherited {
        (
            UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned().unwrap()),
            UnixStream::from(std::io::stdout().as_fd().try_clone_to_owned().unwrap()),
        )
    } else {
        UnixStream::pair().unwrap()
    };
    for socket in [&send, &recv] {
        socket.set_read_timeout(timeout).unwrap();
        socket.set_write_timeout(timeout).unwrap();
    }
    // The sequence number is the only changing field in these repeated inputs.
    let mut check = expected.clone();
    check[20..24].copy_from_slice(&count.to_be_bytes());
    equal("sequence position", &baseline(count, sap, mode), &check);
    let warmup = if COST { 128 } else { 8 };
    let capacity = if COST { count as usize } else { 0 };
    let mut starts = Vec::with_capacity(capacity);
    let mut local = Some(Receiver {
        socket: recv,
        expected,
        data: vec![0; size],
    });
    // Serial mode requires a full part to fit the socket. It removes the hand-off
    // between threads and measures a send followed by an immediate verified read.
    let reader = (command != "serial").then(|| {
        let mut receiver = local.take().unwrap();
        thread::spawn(move || {
            let mut finishes = Vec::with_capacity(capacity);
            for _ in 0..batches {
                for n in [warmup, count] {
                    for seq in 1..=n {
                        receiver.receive(seq);
                        if COST && n == count {
                            finishes.push(Instant::now());
                        }
                    }
                    receiver.socket.write_all(&[1]).unwrap();
                }
            }
            receiver.finish();
            finishes
        })
    });
    let mut scratch = vec![0; size];
    let mut header = vec![0; Fragment::new(0, kit, mode).unwrap().header_len()];
    let mut packed = vec![0; Fragment::new(0, kit, mode).unwrap().packed_audio_len()];
    for round in 0..rounds {
        let mut order = writers.to_vec();
        order.rotate_left(round % writers.len());
        if round >= writers.len() {
            order.reverse();
        }
        for writer in order {
            for n in [warmup, count] {
                let timer = Instant::now();
                for seq in 1..=n {
                    if COST && n == count {
                        starts.push(Instant::now());
                    }
                    let fragment =
                        || Fragment::new(black_box(seq), black_box(kit), black_box(mode)).unwrap();
                    match writer {
                        Sapflow => send
                            .write_all(&baseline(black_box(seq), black_box(sap), black_box(mode)))
                            .unwrap(),
                        Owned => send
                            .write_all(&candidate(black_box(seq), black_box(kit), black_box(mode)))
                            .unwrap(),
                        Packed => {
                            let f = fragment();
                            let mut parts = f.parts_with_packed_audio(&mut packed).unwrap();
                            vectored::drain(&mut send, &mut parts).unwrap();
                        }
                        Reused => {
                            let f = fragment();
                            send.write_all(f.write_into(&mut scratch).unwrap()).unwrap();
                        }
                        Vectored => {
                            let f = fragment();
                            let mut parts = f.parts(&mut header).unwrap();
                            vectored::drain(&mut send, &mut parts).unwrap();
                        }
                    }
                    if let Some(receiver) = &mut local {
                        receiver.receive(seq);
                    }
                }
                if reader.is_some() {
                    let mut ack = [0];
                    send.read_exact(&mut ack).unwrap();
                    assert_eq!(ack, [1]);
                }
                let elapsed = timer.elapsed().as_nanos();
                if !COST && n == count {
                    let mean = elapsed / u128::from(n);
                    if inherited {
                        eprintln!("{case} {size} {n} {round} {writer:?} {mean}");
                    } else {
                        println!("{case} {size} {n} {round} {writer:?} {mean}");
                    }
                }
            }
        }
    }
    send.shutdown(Shutdown::Write).unwrap();
    if let Some(reader) = reader {
        let finishes = reader.join().unwrap();
        if COST {
            assert_eq!(starts.len(), capacity);
            assert_eq!(finishes.len(), capacity);
            let mut latency: Vec<_> = starts
                .into_iter()
                .zip(finishes)
                .map(|(a, b)| b.checked_duration_since(a).unwrap().as_nanos())
                .collect();
            latency.sort_unstable();
            let percentile = |p: usize| latency[(capacity * p).div_ceil(100) - 1];
            eprintln!(
                "cost {size} {warmup} {count} {:?} {} {} {}",
                writers[0],
                percentile(50),
                percentile(99),
                latency[capacity - 1]
            );
        }
    } else {
        local.unwrap().finish();
    }
}
