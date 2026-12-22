//! Wire layout, sizing, borrowed payloads and refusal behaviour.
use fmp4_kit::*;

const FRAME: Sample<'static> = Sample {
    duration: 1024,
    cts: 0,
    sync: true,
    data: &[1, 2, 3],
};
const AUDIO: TrackRun<'static> = TrackRun {
    track: Track::Audio,
    base_time: 0,
    samples: &[FRAME],
};
const AVC: Avc<'static> = Avc {
    width: 320,
    height: 180,
    sps: &[0x67, 0x4d, 0x40, 13],
    pps: &[0x68, 0xef],
};
const EDIT: Edit = Edit {
    delay: 0,
    media_time: 2112,
    duration: 48_000 * 15,
};
const ROLL: AudioMode = AudioMode::Roll {
    final_duration: None,
};

fn word(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

#[cfg_attr(test, test)]
fn single_aac_with_first_sample_flags() {
    let frag = Fragment::new(1, &[AUDIO], AudioMode::Standard).unwrap();
    let mut space = [0xcc; 116];
    let bytes = frag.write_into(&mut space).unwrap();
    let mut expected = Vec::new();
    for n in [
        104_u32,
        0x6d6f6f66,
        16,
        0x6d666864,
        0,
        1,
        80,
        0x74726166,
        16,
        0x74666864,
        0x20000,
        2,
        20,
        0x74666474,
        1 << 24,
        0,
        0,
        36,
        0x7472756e,
        0x01000b05,
        1,
        112,
        0x02000000,
        1024,
        3,
        0,
        11,
        0x6d646174,
    ] {
        expected.extend(n.to_be_bytes());
    }
    expected.extend([1, 2, 3]);
    assert_eq!(bytes, expected);
    assert_eq!(space[115], 0xcc);
}

#[cfg_attr(test, test)]
fn two_tracks_header_and_borrowed_slices_agree_with_contiguous_output() {
    let v = [
        Sample {
            duration: 3000,
            cts: -3000,
            sync: false,
            data: &[0, 1],
        },
        FRAME,
    ];
    let video = TrackRun {
        track: Track::Video,
        base_time: u64::MAX,
        samples: &v,
    };
    let blank = TrackRun {
        samples: &[],
        ..video
    };
    for runs in [[blank, video, AUDIO], [AUDIO, video, blank]] {
        for mode in [
            AudioMode::Standard,
            ROLL,
            AudioMode::Roll {
                final_duration: Some(576),
            },
        ] {
            let f = Fragment::new(u32::MAX, &runs, mode).unwrap();
            let mut out = vec![0; f.encoded_len()];
            let bytes = f.write_into(&mut out).unwrap();
            #[cfg(feature = "alloc")]
            assert_eq!(bytes, f.to_vec().unwrap());
            let mut header = vec![0; f.header_len()];
            let mut split = f.write_header(&mut header).unwrap().to_vec();
            #[cfg(feature = "alloc")]
            assert_eq!(split, f.header_vec().unwrap());
            for data in f.payloads() {
                split.extend_from_slice(data);
            }
            assert_eq!(bytes, split);
            assert_eq!(word(bytes, 0) as usize + 8, f.header_len());
            assert_eq!(word(bytes, 20), u32::MAX);
            let mut at = 24;
            let mut payload = f.header_len();
            for run in runs.iter().filter(|r| !r.samples.is_empty()) {
                assert_eq!(word(bytes, at + 20), run.track as u32);
                assert_eq!(&bytes[at + 36..at + 44], &run.base_time.to_be_bytes());
                assert_eq!(word(bytes, at + 60) as usize, payload);
                if run.track == Track::Video {
                    assert_eq!(word(bytes, at + 52), 0x01000f01);
                    assert_eq!(word(bytes, at + 72), 0x01010000);
                    assert_eq!(word(bytes, at + 76) as i32, -3000);
                } else {
                    let len = if matches!(
                        mode,
                        AudioMode::Roll {
                            final_duration: Some(_)
                        }
                    ) {
                        576
                    } else {
                        1024
                    };
                    assert_eq!(word(bytes, at + 68), len);
                    if mode != AudioMode::Standard {
                        assert_eq!(&bytes[at + 84..at + 88], b"sbgp");
                    }
                }
                for s in run.samples {
                    assert_eq!(&bytes[payload..payload + s.data.len()], s.data);
                    payload += s.data.len();
                }
                at += word(bytes, at) as usize;
            }
            assert_eq!(payload, bytes.len());
            assert_eq!(at + 8, f.header_len());
        }
    }
}

#[cfg_attr(test, test)]
fn mixed_header_tracks_the_original_samples_in_order() {
    let video = [
        Sample {
            duration: 3000,
            cts: -3000,
            sync: false,
            data: &[8, 9, 10],
        },
        Sample {
            duration: 3001,
            cts: i32::MAX,
            sync: true,
            data: &[],
        },
    ];
    let audio = [FRAME; 21];
    for pictures in [&video[..1], &video[..]] {
        for units in [&audio[..1], &audio[..10], &audio[..]] {
            let runs = [
                TrackRun {
                    track: Track::Video,
                    base_time: u64::MAX,
                    samples: pictures,
                },
                TrackRun {
                    track: Track::Audio,
                    base_time: 1 << 33,
                    samples: units,
                },
            ];
            let f = Fragment::new(u32::MAX, &runs, AudioMode::Standard).unwrap();
            let mut dst = vec![0; f.encoded_len()];
            let bytes = f.write_into(&mut dst).unwrap();
            assert_eq!(word(bytes, 84) as usize, f.header_len());
            assert_eq!(
                word(bytes, 148 + pictures.len() * 16) as usize,
                f.header_len() + 3
            );
            #[cfg(feature = "alloc")]
            {
                let mut order = Vec::new();
                let (header, len) =
                    mixed_header(u32::MAX, u64::MAX, pictures, 1 << 33, units, |s| {
                        order.push(s.duration);
                        *s
                    })
                    .unwrap();
                assert!(
                    order
                        .into_iter()
                        .eq(pictures.iter().chain(units).map(|s| s.duration))
                );
                assert_eq!(len, bytes.len());
                assert_eq!(header, bytes[..f.header_len()]);
            }
        }
    }
    #[cfg(feature = "alloc")]
    for (v, a) in [(&video[..0], &audio[..]), (&video[..], &audio[..0])] {
        assert_eq!(mixed_header(0, 0, v, 0, a, |s| *s), Err(Error::Empty));
    }
}

#[cfg_attr(test, test)]
fn refusal_does_not_partially_write() {
    let f = Fragment::new(3, &[AUDIO], ROLL).unwrap();
    let mut b = [7; 32];
    assert_eq!(
        f.write_into(&mut b),
        Err(Error::Capacity {
            required: f.encoded_len()
        })
    );
    assert_eq!(
        f.write_header(&mut b),
        Err(Error::Capacity {
            required: f.header_len()
        })
    );
    let init = Init::new(Some(AVC), None, Presentation::Live).unwrap();
    assert_eq!(
        init.write_into(&mut b),
        Err(Error::Capacity {
            required: init.encoded_len()
        })
    );
    assert_eq!(b, [7; 32]);
}

#[cfg_attr(test, test)]
fn invalid_runs_and_eof_are_explicit_errors() {
    let blank = TrackRun {
        samples: &[],
        ..AUDIO
    };
    let video = TrackRun {
        track: Track::Video,
        ..AUDIO
    };
    let short = [Sample {
        duration: 100,
        ..FRAME
    }];
    assert_eq!(Fragment::new(1, &[blank], ROLL).unwrap_err(), Error::Empty);
    assert_eq!(
        Fragment::new(1, &[AUDIO, AUDIO], ROLL).unwrap_err(),
        Error::DuplicateTrack
    );
    let eof = |n| AudioMode::Roll {
        final_duration: Some(n),
    };
    for n in [0, 1025, u32::MAX] {
        assert_eq!(
            Fragment::new(1, &[AUDIO], eof(n)).unwrap_err(),
            Error::Timing
        );
    }
    for run in [
        video,
        TrackRun {
            samples: &short,
            ..AUDIO
        },
    ] {
        assert_eq!(Fragment::new(1, &[run], eof(1)).unwrap_err(), Error::Timing);
    }
    let audio = [FRAME, FRAME];
    let runs = [TrackRun {
        samples: &audio,
        ..AUDIO
    }];
    for n in [1, 576, 1024] {
        let f = Fragment::new(1, &runs, eof(n)).unwrap();
        let mut b = [0; 256];
        let bytes = f.write_into(&mut b).unwrap();
        assert_eq!(word(bytes, 88), 1024);
        assert_eq!(word(bytes, 104), n);
        assert_eq!(audio[1].duration, 1024);
    }
}

#[cfg_attr(test, test)]
fn length_and_signed_offset_limits_precede_payload_allocation() {
    let shared = vec![0; 1 << 20];
    let frames = vec![
        Sample {
            data: &shared,
            ..FRAME
        };
        4096
    ];
    let v = TrackRun {
        track: Track::Video,
        samples: &frames,
        base_time: 0,
    };
    assert_eq!(Fragment::new(1, &[v], ROLL).unwrap_err(), Error::Overflow);
    let half = TrackRun {
        samples: &frames[..2048],
        ..v
    };
    assert_eq!(
        Fragment::new(1, &[half, AUDIO], ROLL).unwrap_err(),
        Error::Overflow
    );
    assert!(Fragment::new(1, &[AUDIO, half], ROLL).is_ok());
    #[cfg(feature = "alloc")]
    {
        assert_eq!(
            mixed_header(1, 0, half.samples, 0, AUDIO.samples, |s| *s),
            Err(Error::Overflow)
        );
        assert_eq!(
            mixed_header(1, 0, AUDIO.samples, 0, &frames, |s| *s),
            Err(Error::Overflow)
        );
        assert!(mixed_header(1, 0, AUDIO.samples, 0, half.samples, |s| *s).is_ok());
    }
}

#[cfg_attr(test, test)]
fn init_sizing_topology_and_fixed_width_time_fields() {
    let audio = Some(Aac::new(48000, 1).unwrap());
    let mut space = [0; 2048];
    for (v, a) in [(None, audio), (Some(AVC), None), (Some(AVC), audio)] {
        let mut size = None;
        for duration_ms in [0, 1, u64::MAX] {
            let init = Init::new(v, a, Presentation::Recording { duration_ms }).unwrap();
            let bytes = init.write_into(&mut space).unwrap();
            #[cfg(feature = "alloc")]
            assert_eq!(bytes, init.to_vec().unwrap());
            assert_eq!(*size.get_or_insert(bytes.len()), bytes.len());
            assert_eq!(word(bytes, 0), 28);
            assert_eq!(word(bytes, 28) as usize, bytes.len() - 28);
            assert_eq!(&bytes[32..36], b"moov");
            assert_eq!(word(bytes, 64), 1000);
            assert_eq!(&bytes[68..76], &duration_ms.to_be_bytes());
            assert_eq!(
                bytes.windows(4).filter(|&b| b == b"trak").count(),
                usize::from(v.is_some()) + usize::from(a.is_some())
            );
        }
    }
    let mut size = None;
    for duration in [0, 1, 720_000 * 7200_u64] {
        let init = Init::new(
            Some(AVC),
            audio,
            Presentation::Edited {
                audio: Edit { duration, ..EDIT },
                video: Some(Edit {
                    delay: 7200,
                    media_time: 900,
                    duration,
                }),
            },
        )
        .unwrap();
        let bytes = init.write_into(&mut space).unwrap();
        assert_eq!(*size.get_or_insert(bytes.len()), bytes.len());
        assert_eq!(word(bytes, 64), EDIT_TIMESCALE);
        assert_eq!(&bytes[68..76], &(duration + 7200).to_be_bytes());
        assert!(bytes.windows(4).any(|b| b == b"sgpd"));
        assert_eq!(bytes.windows(5).filter(|&b| b == b"elst\x01").count(), 2);
    }
}

#[cfg_attr(test, test)]
fn config_and_edit_checks() {
    for (hz, ch) in [(48000, 0), (44100, 3), (96000, 1), (47999, 1)] {
        assert_eq!(Aac::new(hz, ch), Err(Error::Config));
    }
    let mono = Some(Aac::new(48000, 1).unwrap());
    let long = vec![0x67; 65536];
    for v in [
        Avc { width: 0, ..AVC },
        Avc { sps: &[], ..AVC },
        Avc { pps: &[], ..AVC },
        Avc { sps: &long, ..AVC },
        Avc {
            pps: &[0x67],
            ..AVC
        },
    ] {
        assert_eq!(
            Init::new(Some(v), mono, Presentation::Live).unwrap_err(),
            Error::Config
        );
    }
    assert_eq!(
        Init::new(None, None, Presentation::Live).unwrap_err(),
        Error::Empty
    );
    let edited = |audio| Presentation::Edited { audio, video: None };
    assert_eq!(
        Init::new(Some(AVC), mono, edited(EDIT)).unwrap_err(),
        Error::Timing
    );
    assert_eq!(
        Init::new(None, Some(Aac::new(44100, 2).unwrap()), edited(EDIT)).unwrap_err(),
        Error::Config
    );
    for edit in [
        Edit {
            delay: u64::MAX,
            ..EDIT
        },
        Edit {
            media_time: u64::MAX,
            ..EDIT
        },
    ] {
        assert_eq!(
            Init::new(None, mono, edited(edit)).unwrap_err(),
            Error::Overflow
        );
    }
}

#[cfg_attr(test, test)]
fn partial_writes_preserve_bytes_and_borrowed_storage() {
    let frames = [
        Sample { data: &[], ..FRAME },
        FRAME,
        FRAME,
        Sample { data: &[], ..FRAME },
    ];
    let video = [Sample {
        data: &[7, 8, 9, 10],
        sync: false,
        cts: -2,
        duration: 3000,
    }];
    let runs = [
        TrackRun {
            samples: &frames,
            ..AUDIO
        },
        TrackRun {
            samples: &[],
            ..AUDIO
        },
        TrackRun {
            track: Track::Video,
            base_time: 42,
            samples: &video,
        },
    ];
    let fragment = Fragment::new(10, &runs, ROLL).unwrap();
    let mut scratch = [0xcc; 512];
    let expected = fragment.write_into(&mut scratch).unwrap();
    let mut header = [0xbd; 512];
    let h = fragment.header_len();
    assert!(
        matches!(fragment.parts(&mut header[..h-1]),Err(Error::Capacity {required}) if required==h)
    );
    assert_eq!(header, [0xbd; 512]);
    let start = fragment.parts(&mut header).unwrap();
    assert_eq!(start.remaining(), expected.len());
    let slices: Vec<_> = start.chunks().collect();
    assert_eq!(slices.len(), 4);
    assert_eq!(slices[0], &expected[..h]);
    assert!(core::ptr::eq(slices[1], frames[1].data));
    assert!(core::ptr::eq(slices[3], video[0].data));
    for split in 0..=expected.len() {
        let mut progress = start.clone();
        progress.advance(split).unwrap();
        let left = expected.len() - split;
        assert_eq!(progress.remaining(), left);
        assert!(progress.advance(left + 1).is_err());
        assert!(progress.advance(usize::MAX).is_err());
        assert_eq!(progress.remaining(), left);
        let tail = progress.chunks().flatten().copied().collect::<Vec<_>>();
        assert_eq!(tail, expected[split..]);
        progress.advance(left).unwrap();
        assert_eq!(progress.remaining(), 0);
        assert_eq!(progress.chunks().next(), None);
    }
    let mut progress = start;
    for remaining in (1..=expected.len()).rev() {
        assert_eq!(progress.remaining(), remaining);
        let bytes = progress.chunks().next().unwrap();
        assert_eq!(bytes[0], expected[expected.len() - remaining]);
        progress.advance(1).unwrap();
    }
    assert_eq!(progress.chunks().next(), None);
}

#[cfg_attr(test, test)]
fn packed_audio_keeps_video_borrowed_in_both_track_orders() {
    let silence = Sample { data: &[], ..FRAME };
    let audio_samples = [
        FRAME,
        silence,
        Sample {
            data: &[4, 5],
            ..FRAME
        },
    ];
    let video_samples = [
        silence,
        Sample {
            data: &[6, 7],
            ..FRAME
        },
        FRAME,
    ];
    let audio = TrackRun {
        samples: &audio_samples,
        ..AUDIO
    };
    let video = TrackRun {
        track: Track::Video,
        samples: &video_samples,
        ..AUDIO
    };
    let empty = TrackRun {
        samples: &[],
        ..AUDIO
    };
    let silent = TrackRun {
        samples: &[silence],
        ..AUDIO
    };
    // The header and AAC share a slice only when audio precedes video.
    for (runs, chunks_expected, audio_bytes, audio_tail) in [
        ([video, empty, audio], 4, 5, true),
        ([audio, empty, video], 3, 5, false),
        ([empty, audio, empty], 1, 5, false),
        ([video, empty, empty], 3, 0, false),
        ([video, silent, empty], 3, 0, false),
        ([silent, empty, empty], 1, 0, false),
    ] {
        let f = Fragment::new(42, &runs, ROLL).unwrap();
        let mut full = [0; 512];
        let expected = f.write_into(&mut full).unwrap();
        let required = f.header_len() + audio_bytes;
        assert_eq!(f.packed_audio_len(), required);
        let mut scratch = [0xcc; 512];
        assert_eq!(
            f.parts_with_packed_audio(&mut scratch[..required - 1])
                .unwrap_err(),
            Error::Capacity { required }
        );
        assert_eq!(scratch, [0xcc; 512]);
        let start = f.parts_with_packed_audio(&mut scratch).unwrap();
        let chunks: Vec<_> = start.chunks().collect();
        assert_eq!(chunks.len(), chunks_expected);
        if chunks_expected > 1 {
            assert!(core::ptr::eq(chunks[1], video_samples[1].data));
            assert!(core::ptr::eq(chunks[2], video_samples[2].data));
        }
        if audio_bytes != 0 {
            let buf = if audio_tail {
                chunks[3]
            } else {
                &chunks[0][f.header_len()..]
            };
            assert_eq!(buf, &[1, 2, 3, 4, 5]);
            assert!(!core::ptr::eq(buf.as_ptr(), audio_samples[0].data.as_ptr()));
        }
        for split in 0..=expected.len() {
            let mut part = start.clone();
            part.advance(split).unwrap();
            assert_eq!(part.remaining(), expected.len() - split);
            assert_eq!(part.advance(part.remaining() + 1), Err(Error::Progress));
            assert!(
                part.chunks()
                    .flatten()
                    .copied()
                    .eq(expected[split..].iter().copied())
            );
        }
        let mut part = start;
        for byte in expected {
            assert_eq!(part.chunks().next().unwrap()[0], *byte);
            part.advance(1).unwrap();
        }
        assert_eq!(part.chunks().count(), 0);
        assert_eq!(scratch[required..], [0xcc; 512][required..]);
    }
}

#[cfg_attr(test, test)]
fn zero_payload_fragment_has_only_a_header() {
    let runs = [TrackRun {
        samples: &[Sample { data: &[], ..FRAME }],
        ..AUDIO
    }];
    let f = Fragment::new(1, &runs, AudioMode::Standard).unwrap();
    let mut header = [0; 128];
    let mut parts = f.parts(&mut header).unwrap();
    assert_eq!(parts.chunks().count(), 1);
    parts.advance(f.header_len()).unwrap();
    assert_eq!(parts.remaining(), 0);
    assert_eq!(parts.chunks().next(), None);
}

#[cfg_attr(test, test)]
fn explicit_empty_fragment() {
    let f = Fragment::empty(123);
    let mut dst = [0; 32];
    assert_eq!(f.encoded_len(), dst.len());
    assert_eq!(f.payloads().count(), 0);
    let bytes = f.write_into(&mut dst).unwrap();
    assert_eq!(word(bytes, 0), 24);
    assert_eq!(word(bytes, 20), 123);
    assert_eq!(&bytes[24..], b"\0\0\0\x08mdat");
}

#[cfg_attr(test, test)]
fn indexed_passthrough_keeps_media_clock_and_config() {
    for (object, index, channels) in [(0, 3, 1), (31, 3, 1), (2, 13, 1), (2, 3, 16)] {
        assert_eq!(
            Aac::from_indexed(object, index, channels),
            Err(Error::Config)
        );
    }
    assert_eq!(Aac::from_indexed(2, 3, 1), Aac::new(48000, 1));
    for (object, index, channels, rate) in
        [(1, 0, 6, 96000u32), (4, 1, 0, 88200), (30, 12, 15, 7350)]
    {
        let config = Aac::from_indexed(object, index, channels).unwrap();
        assert_eq!(config.sample_rate(), rate);
        let init = Init::new(
            None,
            Some(config),
            Presentation::Recording { duration_ms: 0 },
        )
        .unwrap();
        let mut space = [0; 1024];
        let b = init.write_into(&mut space).unwrap();
        let pos = |id: &[u8]| b.windows(4).position(|w| w == id).unwrap();
        assert_eq!(word(b, pos(b"mdhd") + 24), rate);
        assert_eq!(word(b, pos(b"mp4a") + 28), rate.min(65535) << 16);
        let i = pos(b"esds") + 30;
        assert_eq!(
            &b[i..i + 2],
            &[(object << 3) | (index >> 1), (index << 7) | (channels << 3)]
        );
    }
    let other = Aac::from_indexed(1, 3, 1).unwrap();
    assert_eq!(
        Init::new(
            None,
            Some(other),
            Presentation::Edited {
                audio: EDIT,
                video: None
            }
        )
        .unwrap_err(),
        Error::Config
    );
}

// Run the same assertions on targets without a libtest runner. A successful
// return carries the number of completed cases back to the host.
#[cfg(not(test))]
fn main() -> std::process::ExitCode {
    let checks: &[fn()] = &[
        single_aac_with_first_sample_flags,
        two_tracks_header_and_borrowed_slices_agree_with_contiguous_output,
        mixed_header_tracks_the_original_samples_in_order,
        refusal_does_not_partially_write,
        invalid_runs_and_eof_are_explicit_errors,
        length_and_signed_offset_limits_precede_payload_allocation,
        init_sizing_topology_and_fixed_width_time_fields,
        config_and_edit_checks,
        partial_writes_preserve_bytes_and_borrowed_storage,
        packed_audio_keeps_video_borrowed_in_both_track_orders,
        zero_payload_fragment_has_only_a_header,
        explicit_empty_fragment,
        indexed_passthrough_keeps_media_clock_and_config,
        opus_headers_use_the_live_packet_clock_and_channel_mapping,
        odd_and_even_multi_sample_runs_preserve_wire_layout_and_trim,
        hevc_and_av1_inits_round_trip,
    ];
    for check in checks {
        check();
    }
    std::process::ExitCode::from(u8::try_from(checks.len()).unwrap())
}

#[cfg_attr(test, test)]
fn opus_headers_use_the_live_packet_clock_and_channel_mapping() {
    for video in [None, Some(AVC)] {
        for channels in [1, 2] {
            let mut buf = [0; 2048];
            let init = Init::with_opus(video, channels, Presentation::Live).expect("Opus");
            let bytes = init.write_into(&mut buf).expect("header");
            let at = bytes
                .windows(4)
                .position(|w| w == b"Opus")
                .expect("sample entry")
                - 4;
            assert_eq!(word(bytes, at), 55);
            assert_eq!(word(bytes, at + 24), (u32::from(channels) << 16) | 16);
            assert_eq!(word(bytes, at + 32), 48_000 << 16);
            assert_eq!(
                &bytes[at + 36..at + 55],
                &[
                    0, 0, 0, 19, b'd', b'O', b'p', b's', 0, channels, 0, 0, 0, 0, 0xbb, 0x80, 0, 0,
                    0
                ]
            );
            let file = |duration_ms| {
                Init::with_opus(video, channels, Presentation::Recording { duration_ms })
                    .expect("file")
                    .encoded_len()
            };
            assert_eq!(file(0), file(u64::MAX));
        }
    }
    for channels in [0, 3, 255] {
        assert!(matches!(
            Init::with_opus(None, channels, Presentation::Live),
            Err(Error::Config)
        ));
    }
    assert!(matches!(
        Init::with_opus(
            None,
            1,
            Presentation::Edited {
                audio: EDIT,
                video: None
            }
        ),
        Err(Error::Config)
    ));
}

#[cfg_attr(test, test)]
fn odd_and_even_multi_sample_runs_preserve_wire_layout_and_trim() {
    let payload_v = [0x41u8; 7];
    let payload_a = [0x71u8; 5];
    for (vc, ac) in [(1usize, 1usize), (2, 3), (3, 2), (17, 24), (24, 17)] {
        let video: Vec<_> = (0..vc)
            .map(|i| Sample {
                duration: 3000 + i as u32,
                cts: if i % 2 == 0 { 0 } else { -900 },
                sync: i == 0 || i % 5 == 0,
                data: &payload_v[..(i % payload_v.len())],
            })
            .collect();
        let audio: Vec<_> = (0..ac)
            .map(|i| Sample {
                duration: 1024,
                cts: 0,
                sync: true,
                data: &payload_a[..(i % payload_a.len())],
            })
            .collect();
        let runs = [
            TrackRun {
                track: Track::Video,
                base_time: 90_000,
                samples: &video,
            },
            TrackRun {
                track: Track::Audio,
                base_time: 48_000,
                samples: &audio,
            },
        ];
        for mode in [
            AudioMode::Standard,
            ROLL,
            AudioMode::Roll {
                final_duration: Some(576),
            },
        ] {
            let f = Fragment::new(9, &runs, mode).unwrap();
            let mut full = vec![0; f.encoded_len()];
            let wire = f.write_into(&mut full).unwrap();
            let mut hdr = vec![0; f.header_len()];
            let prefix = f.write_header(&mut hdr).unwrap();
            assert_eq!(prefix, &wire[..f.header_len()]);
            #[cfg(feature = "alloc")]
            {
                assert_eq!(f.to_vec().unwrap(), wire);
                assert_eq!(f.header_vec().unwrap(), prefix);
                if mode == AudioMode::Standard {
                    let (mh, total) =
                        mixed_header(9, 90_000, &video, 48_000, &audio, |s| *s).unwrap();
                    assert_eq!(total, wire.len());
                    assert_eq!(mh, prefix);
                }
            }
            // Check every audio sample's duration (especially final trim on odd/even/single counts).
            let video_traf_len = word(wire, 24) as usize;
            let audio_traf = 24 + video_traf_len;
            let audio_entries = audio_traf + 64;
            for i in 0..ac {
                let dur = if ac == 1 {
                    word(wire, audio_entries + 4)
                } else {
                    word(wire, audio_entries + i * 16)
                };
                let expected = if i + 1 == ac
                    && matches!(
                        mode,
                        AudioMode::Roll {
                            final_duration: Some(576)
                        }
                    ) {
                    576
                } else {
                    1024
                };
                assert_eq!(dur, expected);
            }
            // Verify Parts::chunks fold() and next() agree on borrowed and packed cursors.
            let mut pbuf = vec![0; f.header_len()];
            let parts = f.parts(&mut pbuf).unwrap();
            let mut via_next = Vec::new();
            for chunk in parts.chunks() {
                via_next.extend_from_slice(chunk);
            }
            let mut via_fold = Vec::new();
            parts.chunks().for_each(|c| via_fold.extend_from_slice(c));
            assert_eq!(via_next, wire);
            assert_eq!(via_fold, wire);
            assert_eq!(
                parts.chunks().count(),
                parts.chunks().collect::<Vec<_>>().len()
            );

            let mut pkbuf = vec![0; f.packed_audio_len()];
            let packed = f.parts_with_packed_audio(&mut pkbuf).unwrap();
            let mut pk_fold = Vec::new();
            packed.chunks().for_each(|c| pk_fold.extend_from_slice(c));
            assert_eq!(pk_fold, wire);
        }
    }
}

#[cfg_attr(test, test)]
fn hevc_and_av1_inits_round_trip() {
    use fmp4_kit::read::{TrackCodec, parse_init};

    let hvcc = [
        0x01, 0x01, 0x60, 0x00, 0x00, 0x00, 0x90, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1e, 0xf0, 0x00,
        0xfc, 0xfd, 0xf8, 0xf8, 0x00, 0x00, 0x0f, 0x03, 0xa0, 0x00, 0x01, 0x00, 0x04, 0x40, 0x01,
        0x0c, 0x01, 0xa1, 0x00, 0x01, 0x00, 0x04, 0x42, 0x01, 0x01, 0x01, 0xa2, 0x00, 0x01, 0x00,
        0x04, 0x44, 0x01, 0xc1, 0x72,
    ];
    let av1c = [
        0x81, 0x00, 0x0c, 0x00, 0x0a, 0x0a, 0x00, 0x00, 0x00, 0x03, 0xb4, 0xff, 0x70, 0x0b, 0xe0,
        0x01,
    ];
    let mut buf = [0u8; 2048];
    let hevc = Init::with_tracks(
        Some(VideoConfig::Hevc(Hevc {
            width: 1920,
            height: 1080,
            sample_entry: HevcSampleEntry::Hvc1,
            hvcc: &hvcc,
        })),
        Some(AudioConfig::Opus { channels: 2 }),
        Presentation::Live,
    )
    .unwrap();
    let hb = hevc.write_into(&mut buf).unwrap();
    let hp = parse_init(hb).unwrap();
    assert!(matches!(hp.track(1).unwrap().codec, TrackCodec::Hevc(_)));

    let av1 = Init::with_tracks(
        Some(VideoConfig::Av1(Av1 {
            width: 1280,
            height: 720,
            av1c: &av1c,
        })),
        None,
        Presentation::Live,
    )
    .unwrap();
    let ab = av1.write_into(&mut buf).unwrap();
    let ap = parse_init(ab).unwrap();
    assert!(matches!(ap.track(1).unwrap().codec, TrackCodec::Av1(_)));
}
