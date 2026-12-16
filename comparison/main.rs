//! Optional development harness. The library never imports Sapflow or bytes.
#![forbid(unsafe_code)]
use bytes::Bytes;
use fmp4_kit::{Aac, AudioMode, Avc, Edit, Fragment, Init, Presentation, Sample, Track, TrackRun};
use sapflow_hls::{
    codec::{self, AacConfig, H264Config},
    fmp4 as old,
    recording_timing::RecordingPresentation,
};
use std::{
    fs,
    hint::black_box,
    path::Path,
    time::{Duration, Instant},
};

fn equal(kind: &str, a: &[u8], b: &[u8]) {
    assert!(!a.is_empty());
    if a != b {
        let pos = a
            .iter()
            .zip(b)
            .position(|(x, y)| x != y)
            .unwrap_or(a.len().min(b.len()));
        panic!(
            "{kind} first difference at {pos}, lengths {} and {}. Sapflow {:02x?}, kit {:02x?}",
            a.len(),
            b.len(),
            &a[pos..a.len().min(pos + 20)],
            &b[pos..b.len().min(pos + 20)]
        );
    }
}

fn avc(v: &H264Config) -> Avc<'_> {
    Avc {
        width: v.width,
        height: v.height,
        sps: &v.sps,
        pps: &v.pps,
    }
}

fn aac(a: &AacConfig) -> Aac {
    Aac::new(a.sample_rate, a.channels).unwrap()
}

fn check_init() {
    let mut checked = 0;
    let v = H264Config {
        sps: vec![0x67, 0x4d, 0x40, 13],
        pps: vec![0x68, 0xef],
        width: 320,
        height: 180,
        fps: None,
    };
    let mut compare = |expected: Bytes, init: Init<'_>| {
        let mut storage = vec![0; init.encoded_len()];
        equal("init", &expected, init.write_into(&mut storage).unwrap());
        equal("owned init", &expected, &init.to_vec().unwrap());
        checked += 1;
    };
    for a in [
        None,
        Some([0x11, 0x88]),
        Some([0x11, 0x90]),
        Some([0x12, 0x10]),
        Some([0x15, 0x88]),
    ] {
        let audio = a.map(|asc| AacConfig::from_audio_specific_config(&asc).unwrap());
        let audio = audio.as_ref();
        compare(
            old::init_segment(&v, audio),
            Init::new(Some(avc(&v)), audio.map(aac), Presentation::Live).unwrap(),
        );
        for duration_ms in [0, 1, u32::MAX as u64 + 1, u64::MAX] {
            for video in [Some(&v), None] {
                if video.is_none() && audio.is_none() {
                    continue;
                }
                compare(
                    old::init_segment_for_tracks(video, audio, Duration::from_millis(duration_ms))
                        .unwrap(),
                    Init::new(
                        video.map(avc),
                        audio.map(aac),
                        Presentation::Recording { duration_ms },
                    )
                    .unwrap(),
                );
            }
        }
    }
    let a = AacConfig::from_audio_specific_config(&[0x11, 0x88]).unwrap();
    for start in [0, 1440] {
        for units in [97, 400_000] {
            for video in [None, Some(&v)] {
                for tail in [0, 860] {
                    let end = 270001;
                    let t = RecordingPresentation {
                        audio_start: start,
                        audio_frames: units * 1024,
                        leading_frames: 2112,
                        trailing_frames: tail,
                        video_start: video.map(|_| 27000),
                        video_end: video.map(|_| end),
                    };
                    let audio = Edit {
                        delay: start * 15,
                        media_time: start + 2112,
                        duration: (units * 1024 - 2112 - u64::from(tail)) * 15,
                    };
                    let presentation = Presentation::Edited {
                        audio,
                        video: video.map(|_| Edit {
                            delay: 27000 * 8,
                            media_time: 27000,
                            duration: (end - 27000) * 8,
                        }),
                    };
                    compare(
                        old::init_segment_for_native_recording(video, &a, &t).unwrap(),
                        Init::new(video.map(avc), Some(aac(&a)), presentation).unwrap(),
                    );
                }
            }
        }
    }
    println!("exact initialisation pairs {checked}");
}

fn view(sample: &old::Sample) -> Sample<'_> {
    Sample {
        duration: sample.duration,
        cts: sample.cts,
        sync: sample.sync,
        data: &sample.data,
    }
}

fn baseline(n: u32, runs: &[old::TrackRun<'_>], mode: AudioMode) -> Bytes {
    match mode {
        AudioMode::Standard => old::encode_part(n, runs),
        AudioMode::Roll {
            final_duration: None,
        } => old::encode_native_recording_part(n, runs),
        AudioMode::Roll {
            final_duration: Some(d),
        } => old::encode_native_recording_part_with_final_audio_duration(n, runs, d),
    }
}

fn candidate(n: u32, runs: &[TrackRun<'_>], mode: AudioMode) -> Bytes {
    Fragment::new(n, runs, mode)
        .unwrap()
        .to_vec()
        .unwrap()
        .into()
}

fn check_fragments() {
    let mut checked = 0;
    for seed in 0u32..512 {
        let sample = |i: u32, video: bool| old::Sample {
            duration: if video { 3000 + i } else { 1024 },
            sync: !video || i % 5 == 0,
            cts: if video {
                [-3000, 0, 3000, i32::MIN, i32::MAX][i as usize % 5]
            } else {
                0
            },
            data: Bytes::from(vec![
                (seed + i) as u8;
                ((seed * 27 + i * 139) % 4096) as usize
            ]),
        };
        let video: Vec<_> = (0..seed % 13).map(|i| sample(i, true)).collect();
        let audio: Vec<_> = (0..if video.is_empty() { 1 } else { seed % 11 })
            .map(|i| sample(i, false))
            .collect();
        let originals = [
            old::TrackRun {
                track_id: 1,
                base_time: u64::MAX - seed as u64,
                samples: &video,
            },
            old::TrackRun {
                track_id: 2,
                base_time: seed as u64 * 1024,
                samples: &audio,
            },
        ];
        for (order, mut runs) in [originals.clone(), originals].into_iter().enumerate() {
            if order == 1 {
                runs.reverse();
            }
            let kit_samples = runs
                .each_ref()
                .map(|r| r.samples.iter().map(view).collect::<Vec<_>>());
            let kit_runs: [_; 2] = std::array::from_fn(|i| TrackRun {
                track: if runs[i].track_id == 1 {
                    Track::Video
                } else {
                    Track::Audio
                },
                base_time: runs[i].base_time,
                samples: &kit_samples[i],
            });
            for mode in [
                AudioMode::Standard,
                AudioMode::Roll {
                    final_duration: None,
                },
                AudioMode::Roll {
                    final_duration: Some(1),
                },
                AudioMode::Roll {
                    final_duration: Some(576),
                },
                AudioMode::Roll {
                    final_duration: Some(1024),
                },
            ] {
                if audio.is_empty()
                    && matches!(
                        mode,
                        AudioMode::Roll {
                            final_duration: Some(_)
                        }
                    )
                {
                    continue;
                }
                let n = match seed {
                    0 => 0,
                    1 => u32::MAX,
                    _ => seed,
                };
                let expected = baseline(n, &runs, mode);
                equal("fragment", &expected, &candidate(n, &kit_runs, mode));
                let frag = Fragment::new(n, &kit_runs, mode).unwrap();
                let mut parts = vec![0; frag.header_len()];
                frag.write_header(&mut parts).unwrap();
                for p in frag.payloads() {
                    parts.extend_from_slice(p);
                }
                equal("scatter", &expected, &parts);
                let mut header = vec![0; frag.header_len()];
                let mut packed = vec![0; frag.packed_audio_len()];
                for (name, mut pending) in [
                    ("partial", frag.parts(&mut header).unwrap()),
                    (
                        "packed audio",
                        frag.parts_with_packed_audio(&mut packed).unwrap(),
                    ),
                ] {
                    let mut received = Vec::with_capacity(expected.len());
                    while pending.remaining() > 0 {
                        let n = pending.remaining().min(137 + seed as usize);
                        received.extend(pending.chunks().flatten().take(n).copied());
                        pending.advance(n).unwrap();
                    }
                    equal(name, &expected, &received);
                }
                checked += 1;
            }
        }
    }
    println!("exact generated fragment pairs {checked}");
}

fn media(dir: &Path) {
    let frames: Vec<_> = (0..5)
        .map(|i| codec::access_unit(&fs::read(dir.join(format!("v{i}"))).unwrap()))
        .collect();
    let h = H264Config::new(
        frames[0].sps.as_deref().unwrap(),
        frames[0].pps.as_deref().unwrap(),
    )
    .unwrap();
    let compressed = fs::read(dir.join("fixture.aac")).unwrap();
    let audio = codec::adts_frames(&compressed);
    assert!(audio.len() >= frames.len());
    let a = audio[0].0;
    let mut output = Init::new(Some(avc(&h)), Some(aac(&a)), Presentation::Live)
        .unwrap()
        .to_vec()
        .unwrap();
    equal("generated init", &old::init_segment(&h, Some(&a)), &output);
    for (i, frame) in frames.iter().enumerate() {
        let start = i * audio.len() / frames.len();
        let end = (i + 1) * audio.len() / frames.len();
        let v = [old::Sample {
            duration: 18000,
            cts: 0,
            sync: frame.idr,
            data: Bytes::copy_from_slice(&frame.data),
        }];
        let s: Vec<_> = audio[start..end]
            .iter()
            .map(|(_, p)| old::Sample {
                duration: 1024,
                cts: 0,
                sync: true,
                data: Bytes::copy_from_slice(p),
            })
            .collect();
        let runs = [
            old::TrackRun {
                track_id: 1,
                base_time: i as u64 * 18000,
                samples: &v,
            },
            old::TrackRun {
                track_id: 2,
                base_time: start as u64 * 1024,
                samples: &s,
            },
        ];
        let vs = [view(&v[0])];
        let samples = s.iter().map(view).collect::<Vec<_>>();
        let kr = [
            TrackRun {
                track: Track::Video,
                base_time: runs[0].base_time,
                samples: &vs,
            },
            TrackRun {
                track: Track::Audio,
                base_time: runs[1].base_time,
                samples: &samples,
            },
        ];
        let part = candidate(i as u32 + 1, &kr, AudioMode::Standard);
        equal(
            "generated part",
            &old::encode_part(i as u32 + 1, &runs),
            &part,
        );
        let f = Fragment::new(i as u32 + 1, &kr, AudioMode::Standard).unwrap();
        let mut storage = vec![0; f.packed_audio_len()];
        let packed = f.parts_with_packed_audio(&mut storage).unwrap();
        let start = output.len();
        for chunk in packed.chunks() {
            output.extend_from_slice(chunk);
        }
        equal("generated packed part", &part, &output[start..]);
    }
    fs::write(dir.join("out.mp4"), output).unwrap();
    println!("exact generated AVC/AAC init + five fragments");
}

#[cfg(unix)]
mod delivery;

mod mixed;

fn benchmark(command: &str) {
    const N: u32 = 2000;
    const ROUNDS: usize = 8;
    for (case, first, other, count, bytes, mode) in [
        ("single-aac", 0, 0, 1, 32, AudioMode::Standard),
        ("audio", 0, 0, 10, 320, AudioMode::Standard),
        ("mixed", 20_000, 8500, 10, 320, AudioMode::Standard),
        (
            "large-idr",
            512 * 1024,
            32 * 1024,
            10,
            320,
            AudioMode::Standard,
        ),
        (
            "edited",
            20_000,
            8500,
            10,
            320,
            AudioMode::Roll {
                final_duration: Some(576),
            },
        ),
    ] {
        let v: Vec<_> = (0..if first == 0 { 0 } else { 6 })
            .map(|i| old::Sample {
                duration: 3000,
                cts: 0,
                sync: i == 0,
                data: Bytes::from(vec![0x40 + i; if i == 0 { first } else { other }]),
            })
            .collect();
        let a: Vec<_> = (0..count)
            .map(|i| old::Sample {
                duration: 1024,
                cts: 0,
                sync: true,
                data: Bytes::from(vec![0x70 + i; bytes]),
            })
            .collect();
        let old_runs = [
            old::TrackRun {
                track_id: 1,
                base_time: 900_000,
                samples: &v,
            },
            old::TrackRun {
                track_id: 2,
                base_time: 480_000,
                samples: &a,
            },
        ];
        let vs = v.iter().map(view).collect::<Vec<_>>();
        let samples = a.iter().map(view).collect::<Vec<_>>();
        let kr = [
            TrackRun {
                track: Track::Video,
                base_time: 900_000,
                samples: &vs,
            },
            TrackRun {
                track: Track::Audio,
                base_time: 480_000,
                samples: &samples,
            },
        ];
        let start = usize::from(v.is_empty());
        let sap = &old_runs[start..];
        let kit = &kr[start..];
        if matches!(command, "mixed" | "socket" | "serial" | "cost") && case != "mixed" {
            continue;
        }
        if command == "mixed" {
            mixed::measure(sap, kit, mode);
            continue;
        }
        if matches!(command, "delivery" | "socket" | "serial" | "cost") {
            #[cfg(unix)]
            if command == "cost" {
                delivery::measure::<true>(case, sap, kit, mode, command);
            } else {
                delivery::measure::<false>(case, sap, kit, mode, command);
            }
            #[cfg(not(unix))]
            panic!("socket delivery comparison requires Unix");
            #[cfg(unix)]
            continue;
        }
        let encode = |kit_first: bool, n: u32| {
            if kit_first {
                candidate(black_box(n), black_box(kit), black_box(mode))
            } else {
                baseline(black_box(n), black_box(sap), black_box(mode))
            }
        };
        for n in 0..N {
            equal(case, &encode(false, n), &encode(true, n));
        }
        let size = encode(false, 0).len();
        for round in 0..ROUNDS {
            for is_kit in [round % 2 == 1, round % 2 == 0] {
                let mut timings = Vec::with_capacity(N as usize);
                for n in 0..64 {
                    drop(black_box(encode(is_kit, n)));
                }
                let mut total = 0;
                let t = Instant::now();
                for n in 0..N {
                    let data = black_box(encode(is_kit, n));
                    total += data.len();
                }
                let mean = t.elapsed().as_nanos() / u128::from(N);
                assert_eq!(total, size * N as usize);
                for n in 0..N {
                    let t = Instant::now();
                    drop(black_box(encode(is_kit, n)));
                    timings.push(t.elapsed().as_nanos());
                }
                timings.sort_unstable();
                let p99 = timings[(N as usize * 99).div_ceil(100) - 1];
                println!(
                    "{case} {size} {round} {} {mean} {p99}",
                    if is_kit { "kit" } else { "sap" }
                );
            }
        }
    }
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("check") => {
            check_init();
            check_fragments();
        }
        Some(cmd @ ("bench" | "delivery" | "mixed" | "socket" | "serial" | "cost")) => {
            benchmark(cmd)
        }
        Some("media") => media(Path::new(&std::env::args().nth(2).unwrap())),
        _ => panic!("expected check, bench, delivery, mixed, socket, serial, cost or media"),
    }
}
