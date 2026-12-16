//! Time the individual stages of producing the same mixed fragment.
use super::{AudioMode, Fragment, Instant, TrackRun, baseline, black_box, candidate, equal, old};

#[derive(Clone, Copy, Debug)]
enum Stage {
    Sapflow,
    Owned,
    Reused,
    Packed,
    Header,
    Copy,
}

pub(super) fn measure(sap: &[old::TrackRun<'_>], kit: &[TrackRun<'_>], mode: AudioMode) {
    use Stage::*;
    const ORDER: [Stage; 6] = [Sapflow, Owned, Reused, Packed, Header, Copy];
    const N: u32 = 4096;
    let f = Fragment::new(0, kit, mode).unwrap();
    let mut scratch = vec![0; f.encoded_len()];
    let mut header = vec![0; f.header_len()];
    let mut packed = vec![0; f.packed_audio_len()];
    for n in 1..=N {
        let expected = baseline(n, sap, mode);
        let f = Fragment::new(n, kit, mode).unwrap();
        equal("owned", &expected, &candidate(n, kit, mode));
        equal("reused", &expected, f.write_into(&mut scratch).unwrap());
        let mut rest = &expected[..];
        for buf in f.parts_with_packed_audio(&mut packed).unwrap().chunks() {
            equal("packed", &rest[..buf.len()], buf);
            rest = &rest[buf.len()..];
        }
        assert!(rest.is_empty());
        equal(
            "header",
            &expected[..header.len()],
            f.write_header(&mut header).unwrap(),
        );
    }

    // Rotate the starting stage and reverse the second cycle.
    for round in 0..2 * ORDER.len() {
        let mut order = ORDER;
        order.rotate_left(round % ORDER.len());
        if round >= ORDER.len() {
            order.reverse();
        }
        for stage in order {
            for count in [128, N] {
                let start = Instant::now();
                for n in 1..=count {
                    match stage {
                        Sapflow => drop(black_box(baseline(
                            black_box(n),
                            black_box(sap),
                            black_box(mode),
                        ))),
                        Owned => drop(black_box(candidate(
                            black_box(n),
                            black_box(kit),
                            black_box(mode),
                        ))),
                        Reused => {
                            let f = Fragment::new(black_box(n), black_box(kit), black_box(mode))
                                .unwrap();
                            black_box(f.write_into(&mut scratch).unwrap());
                        }
                        Packed => {
                            let f = Fragment::new(black_box(n), black_box(kit), black_box(mode))
                                .unwrap();
                            black_box(f.parts_with_packed_audio(&mut packed).unwrap());
                        }
                        Header => {
                            let f = Fragment::new(black_box(n), black_box(kit), black_box(mode))
                                .unwrap();
                            black_box(f.write_header(&mut header).unwrap());
                        }
                        Copy => {
                            let mut at = header.len();
                            for run in black_box(kit) {
                                for sample in run.samples {
                                    let end = at + sample.data.len();
                                    scratch[at..end].copy_from_slice(sample.data);
                                    at = end;
                                }
                            }
                            black_box(&scratch[header.len()..at]);
                        }
                    }
                }
                let elapsed = start.elapsed().as_nanos();
                if count == N {
                    println!("{round} {stage:?} {}", elapsed / u128::from(N));
                }
            }
        }
    }
}
