//! Exhaustive unit, round-trip and adversarial boundary tests for `fmp4_kit::read`.

use fmp4_kit::read::{
    MAX_AVCC_PARAM_SETS, MAX_BOX_DEPTH, MAX_BOXES_PER_CONTAINER, MAX_FRAGMENT_BYTES,
    MAX_HVCC_ARRAYS, MAX_HVCC_NALUS_PER_ARRAY, MAX_SAMPLES_PER_TRUN, MAX_TRACKS, MAX_TRAFS,
    MAX_TRUNS_PER_TRAF, TrackCodec, parse_fragment, parse_fragment_prefix, parse_init,
    parse_init_prefix,
};
use fmp4_kit::{
    Aac, AudioConfig, AudioMode, Av1, Avc, Edit, Error, Fragment, Hevc, HevcSampleEntry, Init,
    Presentation, Sample, Track, TrackRun, VideoConfig,
};

const AVC: Avc<'static> = Avc {
    width: 1280,
    height: 720,
    sps: &[0x67, 0x4d, 0x40, 0x1f, 0x9a],
    pps: &[0x68, 0xef, 0xbc, 0x80],
};

fn encode_init(init: &Init<'_>) -> Vec<u8> {
    let mut buf = vec![0u8; init.encoded_len()];
    init.write_into(&mut buf).unwrap();
    buf
}

fn encode_frag(frag: &Fragment<'_>) -> Vec<u8> {
    let mut buf = vec![0u8; frag.encoded_len()];
    frag.write_into(&mut buf).unwrap();
    buf
}

fn make_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

fn make_full_box(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut full = vec![
        version,
        (flags >> 16) as u8,
        (flags >> 8) as u8,
        flags as u8,
    ];
    full.extend_from_slice(body);
    make_box(kind, &full)
}

#[test]
fn round_trip_all_init_presentations_and_codecs() {
    let aac = Aac::new(48_000, 2).unwrap();
    for pres in [
        Presentation::Live,
        Presentation::Recording {
            duration_ms: 123_456,
        },
        Presentation::Recording {
            duration_ms: u32::MAX as u64 + 77,
        },
    ] {
        let init = Init::new(Some(AVC), Some(aac), pres).unwrap();
        let init_bytes = encode_init(&init);
        let parsed = parse_init(&init_bytes).unwrap();
        assert_eq!(&parsed.ftyp.major_brand, b"iso5");
        assert_eq!(parsed.timescale, 1000);
        assert_eq!(parsed.track_count(), 2);

        let vt = parsed.track(1).unwrap();
        assert_eq!(&vt.handler, b"vide");
        assert_eq!((vt.width, vt.height), (1280, 720));
        assert_eq!(vt.timescale, 90_000);
        let TrackCodec::Avc(vcfg) = vt.codec else {
            panic!("expected avc");
        };
        assert_eq!(vcfg.sps, AVC.sps);
        assert_eq!(vcfg.pps, AVC.pps);
        assert_eq!(vcfg.nal_length_size, 4);

        let at = parsed.track(2).unwrap();
        assert_eq!(&at.handler, b"soun");
        assert_eq!(at.timescale, 48_000);
        let TrackCodec::Aac(acfg) = at.codec else {
            panic!("expected aac");
        };
        assert_eq!(acfg.channels, 2);
        assert_eq!(acfg.object_type_indication, 0x40);
        assert_eq!(acfg.audio_specific_config, &[0x11, 0x90]);

        match pres {
            Presentation::Live => assert_eq!(parsed.mehd_duration, None),
            Presentation::Recording { duration_ms } => {
                assert_eq!(parsed.mehd_duration, Some(duration_ms));
                assert_eq!(parsed.duration, duration_ms);
            }
            Presentation::Edited { .. } => unreachable!(),
        }
    }

    // Opus init (mono and stereo)
    for channels in [1u8, 2] {
        let opus_init = Init::with_opus(Some(AVC), channels, Presentation::Live).unwrap();
        let opus_bytes = encode_init(&opus_init);
        let parsed = parse_init(&opus_bytes).unwrap();
        let at = parsed.track(2).unwrap();
        assert_eq!(at.timescale, 48_000);
        let TrackCodec::Opus(ocfg) = at.codec else {
            panic!("expected opus");
        };
        assert_eq!(ocfg.channels, channels);
        assert_eq!(ocfg.pre_skip, 0);
        assert_eq!(ocfg.input_sample_rate, 48_000);
        assert_eq!(ocfg.output_gain, 0);
        assert_eq!(ocfg.channel_mapping_family, 0);
    }

    // Edited presentation
    let mono = Aac::new(48_000, 1).unwrap();
    let edited_init = Init::new(
        Some(AVC),
        Some(mono),
        Presentation::Edited {
            audio: Edit {
                delay: 1440 * 15,
                media_time: 2112,
                duration: 48_000 * 15,
            },
            video: Some(Edit {
                delay: 0,
                media_time: 0,
                duration: 90_000 * 8,
            }),
        },
    )
    .unwrap();
    let edited = encode_init(&edited_init);
    let parsed_edited = parse_init(&edited).unwrap();
    assert_eq!(parsed_edited.timescale, 720_000);
    assert_eq!(parsed_edited.track_count(), 2);
}

#[test]
fn round_trip_fragments_and_sample_slices() {
    let v_samples = [
        Sample {
            duration: 3000,
            cts: 1500,
            sync: true,
            data: &[0, 0, 0, 3, 0x65, 1, 2],
        },
        Sample {
            duration: 3000,
            cts: -1500,
            sync: false,
            data: &[0, 0, 0, 2, 0x41, 9],
        },
    ];
    let a_samples = [
        Sample {
            duration: 1024,
            cts: 0,
            sync: true,
            data: &[0xaa, 0xbb, 0xcc],
        },
        Sample {
            duration: 1024,
            cts: 0,
            sync: true,
            data: &[0xdd, 0xee],
        },
    ];
    let runs = [
        TrackRun {
            track: Track::Video,
            base_time: 90_000,
            samples: &v_samples,
        },
        TrackRun {
            track: Track::Audio,
            base_time: 48_000,
            samples: &a_samples,
        },
    ];
    let wire = encode_frag(&Fragment::new(42, &runs, AudioMode::Standard).unwrap());
    let frag = parse_fragment(&wire).unwrap();
    assert_eq!(frag.sequence_number, 42);
    assert_eq!(frag.track_count(), 2);

    let vt = frag.track(1).unwrap();
    assert_eq!(vt.base_media_decode_time, Some(90_000));
    let vtrun = vt.truns().next().unwrap();
    let vslices: Vec<_> = frag.sample_slices(vt, vtrun, None).unwrap().collect();
    assert_eq!(vslices.len(), 2);
    assert_eq!(vslices[0].0.cts, Some(1500));
    assert_eq!(vslices[0].1, v_samples[0].data);
    assert_eq!(vslices[1].0.cts, Some(-1500));
    assert_eq!(vslices[1].1, v_samples[1].data);

    let at = frag.track(2).unwrap();
    assert_eq!(at.base_media_decode_time, Some(48_000));
    let atrun = at.truns().next().unwrap();
    let aslices: Vec<_> = frag.sample_slices(at, atrun, None).unwrap().collect();
    assert_eq!(aslices.len(), 2);
    assert_eq!(aslices[0].1, a_samples[0].data);
    assert_eq!(aslices[1].1, a_samples[1].data);

    // Explicit empty fragment
    let empty = encode_frag(&Fragment::empty(99));
    let parsed_empty = parse_fragment(&empty).unwrap();
    assert_eq!(parsed_empty.sequence_number, 99);
    assert_eq!(parsed_empty.track_count(), 0);
    assert!(parsed_empty.mdat.is_empty());
}

#[test]
fn handles_v0_boxes_multibyte_esds_largesize_and_size_zero() {
    // Construct a minimal v0 mvhd/tkhd/mdhd + 4-byte extended esds length + size=0 mdat.
    let ftyp = make_box(b"ftyp", b"isom\0\0\x02\0isomiso5");
    let mut mvhd_body = vec![0u8; 96];
    mvhd_body[8..12].copy_from_slice(&1000u32.to_be_bytes());
    mvhd_body[12..16].copy_from_slice(&5000u32.to_be_bytes());
    let mvhd = make_full_box(b"mvhd", 0, 0, &mvhd_body);

    let mut tkhd_body = vec![0u8; 80];
    tkhd_body[8..12].copy_from_slice(&2u32.to_be_bytes());
    tkhd_body[16..20].copy_from_slice(&5000u32.to_be_bytes());
    let tkhd = make_full_box(b"tkhd", 0, 7, &tkhd_body);

    let mut mdhd_body = vec![0u8; 20];
    mdhd_body[8..12].copy_from_slice(&44_100u32.to_be_bytes());
    mdhd_body[12..16].copy_from_slice(&88_200u32.to_be_bytes());
    let mdhd = make_full_box(b"mdhd", 0, 0, &mdhd_body);

    let mut hdlr_body = vec![0u8; 21];
    hdlr_body[4..8].copy_from_slice(b"soun");
    let hdlr = make_full_box(b"hdlr", 0, 0, &hdlr_body);

    // 4-byte extended descriptor length encoding (0x80 0x80 0x80 len) as emitted by FFmpeg.
    let esds_payload = [
        0x03, 0x80, 0x80, 0x80, 28, 0x00, 0x02, 0x00, // ES_Descriptor
        0x04, 0x80, 0x80, 0x80, 20, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, // DecoderConfig
        0x05, 0x80, 0x80, 0x80, 2, 0x12, 0x10, // AudioSpecificConfig 44.1kHz stereo
    ];
    let esds = make_full_box(b"esds", 0, 0, &esds_payload);
    let mut mp4a_body = vec![0u8; 28];
    mp4a_body[16..18].copy_from_slice(&2u16.to_be_bytes());
    mp4a_body[24..28].copy_from_slice(&(44_100u32 << 16).to_be_bytes());
    mp4a_body.extend_from_slice(&esds);
    let mp4a = make_box(b"mp4a", &mp4a_body);
    let mut stsd_body = 1u32.to_be_bytes().to_vec();
    stsd_body.extend_from_slice(&mp4a);
    let stsd = make_full_box(b"stsd", 0, 0, &stsd_body);
    let stbl = make_box(b"stbl", &stsd);
    let minf = make_box(b"minf", &stbl);
    let mut mdia_body = Vec::new();
    mdia_body.extend_from_slice(&mdhd);
    mdia_body.extend_from_slice(&hdlr);
    mdia_body.extend_from_slice(&minf);
    let mdia = make_box(b"mdia", &mdia_body);
    let mut trak_body = Vec::new();
    trak_body.extend_from_slice(&tkhd);
    trak_body.extend_from_slice(&mdia);
    let trak = make_box(b"trak", &trak_body);

    let mut moov_body = Vec::new();
    moov_body.extend_from_slice(&mvhd);
    moov_body.extend_from_slice(&trak);
    // Use 64-bit largesize box header (size == 1) on moov.
    let mut moov = 1u32.to_be_bytes().to_vec();
    moov.extend_from_slice(b"moov");
    moov.extend_from_slice(&((moov_body.len() + 16) as u64).to_be_bytes());
    moov.extend_from_slice(&moov_body);

    let mut init = Vec::new();
    init.extend_from_slice(&ftyp);
    init.extend_from_slice(&moov);
    init.extend_from_slice(b"TAIL");

    let (parsed, rem) = parse_init_prefix(&init).unwrap();
    assert_eq!(rem, b"TAIL");
    assert_eq!(parsed.duration, 5000);
    let track = parsed.track(2).unwrap();
    assert_eq!(track.timescale, 44_100);
    let TrackCodec::Aac(aac) = track.codec else {
        panic!("expected aac");
    };
    assert_eq!(aac.audio_specific_config, &[0x12, 0x10]);

    // Fragment with trailing size=0 mdat (to EOF) and leading styp in prefix mode.
    let a = [Sample {
        duration: 1024,
        cts: 0,
        sync: true,
        data: &[1, 2, 3, 4],
    }];
    let frag = encode_frag(
        &Fragment::new(
            7,
            &[TrackRun {
                track: Track::Audio,
                base_time: 0,
                samples: &a,
            }],
            AudioMode::Standard,
        )
        .unwrap(),
    );
    let moof_len = u32::from_be_bytes(frag[0..4].try_into().unwrap()) as usize;
    let mut zero_mdat = frag[..moof_len].to_vec();
    zero_mdat.extend_from_slice(&0u32.to_be_bytes());
    zero_mdat.extend_from_slice(b"mdat");
    zero_mdat.extend_from_slice(&[1, 2, 3, 4]);
    let parsed_frag = parse_fragment(&zero_mdat).unwrap();
    let traf = parsed_frag.track(2).unwrap();
    let trun = traf.truns().next().unwrap();
    let items: Vec<_> = parsed_frag
        .sample_slices(traf, trun, None)
        .unwrap()
        .collect();
    assert_eq!(items[0].1, &[1, 2, 3, 4]);

    let styp = make_box(b"styp", b"msdh\0\0\0\0msdh");
    let mut prefixed = styp;
    prefixed.extend_from_slice(&frag);
    prefixed.extend_from_slice(b"NEXT");
    let (pf, rest) = parse_fragment_prefix(&prefixed).unwrap();
    assert_eq!(pf.sequence_number, 7);
    assert_eq!(rest, b"NEXT");
}

#[test]
fn rejects_truncation_trailing_junk_bad_offsets_and_limits() {
    let aac = Aac::new(48_000, 2).unwrap();
    let init = encode_init(&Init::new(Some(AVC), Some(aac), Presentation::Live).unwrap());
    for cut in 0..init.len() {
        assert!(parse_init(&init[..cut]).is_err(), "cut {cut}");
        assert!(parse_init_prefix(&init[..cut]).is_err(), "prefix cut {cut}");
    }
    let mut with_tail = init.clone();
    with_tail.push(0);
    assert_eq!(parse_init(&with_tail), Err(Error::InvalidFormat));

    let s = [Sample {
        duration: 1024,
        cts: 0,
        sync: true,
        data: &[1, 2, 3, 4],
    }];
    let frag = encode_frag(
        &Fragment::new(
            1,
            &[TrackRun {
                track: Track::Audio,
                base_time: 0,
                samples: &s,
            }],
            AudioMode::Standard,
        )
        .unwrap(),
    );
    for cut in 0..frag.len() {
        assert!(parse_fragment(&frag[..cut]).is_err(), "frag cut {cut}");
    }

    // Corrupt trun data_offset to point past mdat.
    let mut bad_offset = frag.clone();
    let off_pos = 24 + 64 - 4;
    bad_offset[off_pos..off_pos + 4].copy_from_slice(&9999i32.to_be_bytes());
    let parsed = parse_fragment(&bad_offset).unwrap();
    let traf = parsed.track(2).unwrap();
    let trun = traf.truns().next().unwrap();
    assert_eq!(
        parsed.sample_slices(traf, trun, None).err(),
        Some(Error::Truncated)
    );

    // Negative data_offset rejected.
    bad_offset[off_pos..off_pos + 4].copy_from_slice(&(-1i32).to_be_bytes());
    let parsed = parse_fragment(&bad_offset).unwrap();
    let traf = parsed.track(2).unwrap();
    let trun = traf.truns().next().unwrap();
    assert_eq!(
        parsed.sample_slices(traf, trun, None).err(),
        Some(Error::InvalidFormat)
    );

    // Sample count limit enforced.
    let mut too_many = frag.clone();
    let count_pos = 24 + 64 - 8;
    too_many[count_pos..count_pos + 4]
        .copy_from_slice(&((MAX_SAMPLES_PER_TRUN as u32) + 1).to_be_bytes());
    assert_eq!(parse_fragment(&too_many), Err(Error::LimitExceeded));

    // Container box count limit enforced.
    let ftyp = make_box(b"ftyp", b"iso5\0\0\0\x01iso5");
    let mut free_flood = Vec::new();
    for _ in 0..=MAX_BOXES_PER_CONTAINER {
        free_flood.extend_from_slice(&make_box(b"free", &[]));
    }
    free_flood.extend_from_slice(&ftyp);
    assert_eq!(parse_init_prefix(&free_flood), Err(Error::LimitExceeded));

    // Keep public limit constants exercised.
    const {
        assert!(MAX_BOX_DEPTH >= 8);
        assert!(MAX_TRACKS >= 2);
        assert!(MAX_TRAFS >= 2);
        assert!(MAX_TRUNS_PER_TRAF >= 1);
        assert!(MAX_AVCC_PARAM_SETS >= 1);
        assert!(MAX_FRAGMENT_BYTES >= 1024);
    }
}

#[test]
fn rejects_invalid_dops_channels_and_oversized_init() {
    use fmp4_kit::read::MAX_INIT_BYTES;

    let build_opus_init = |dops_body: &[u8]| {
        let ftyp = make_box(b"ftyp", b"iso5\0\0\0\x01iso5");
        let mut mvhd_body = vec![0u8; 96];
        mvhd_body[8..12].copy_from_slice(&1000u32.to_be_bytes());
        let mvhd = make_full_box(b"mvhd", 0, 0, &mvhd_body);

        let mut tkhd_body = vec![0u8; 80];
        tkhd_body[8..12].copy_from_slice(&2u32.to_be_bytes());
        let tkhd = make_full_box(b"tkhd", 0, 7, &tkhd_body);

        let mut mdhd_body = vec![0u8; 20];
        mdhd_body[8..12].copy_from_slice(&48_000u32.to_be_bytes());
        let mdhd = make_full_box(b"mdhd", 0, 0, &mdhd_body);

        let mut hdlr_body = vec![0u8; 21];
        hdlr_body[4..8].copy_from_slice(b"soun");
        let hdlr = make_full_box(b"hdlr", 0, 0, &hdlr_body);

        let dops = make_box(b"dOps", dops_body);
        let mut opus_body = vec![0u8; 28];
        opus_body.extend_from_slice(&dops);
        let opus = make_box(b"Opus", &opus_body);

        let mut stsd_body = 1u32.to_be_bytes().to_vec();
        stsd_body.extend_from_slice(&opus);
        let stsd = make_full_box(b"stsd", 0, 0, &stsd_body);
        let stbl = make_box(b"stbl", &stsd);
        let minf = make_box(b"minf", &stbl);
        let mut mdia = mdhd;
        mdia.extend_from_slice(&hdlr);
        mdia.extend_from_slice(&minf);
        let mdia = make_box(b"mdia", &mdia);
        let mut trak = tkhd;
        trak.extend_from_slice(&mdia);
        let trak = make_box(b"trak", &trak);
        let mut moov = mvhd;
        moov.extend_from_slice(&trak);
        let moov = make_box(b"moov", &moov);

        let mut wire = ftyp;
        wire.extend_from_slice(&moov);
        wire
    };

    // Output channel count 0 is invalid.
    let zero_ch = build_opus_init(&[0, 0, 0, 0, 0, 0, 0xbb, 0x80, 0, 0, 0]);
    assert_eq!(parse_init(&zero_ch), Err(Error::InvalidFormat));

    // Family 1 with stream_count = 0 is invalid.
    let zero_streams = build_opus_init(&[0, 2, 0, 0, 0, 0, 0xbb, 0x80, 0, 0, 1, 0, 0, 0, 1]);
    assert_eq!(parse_init(&zero_streams), Err(Error::InvalidFormat));

    // Family 1 with coupled_count > stream_count is invalid.
    let bad_coupled = build_opus_init(&[0, 2, 0, 0, 0, 0, 0xbb, 0x80, 0, 0, 1, 1, 2, 0, 1]);
    assert_eq!(parse_init(&bad_coupled), Err(Error::InvalidFormat));

    // Family 1 with channel mapping referencing nonexistent decoded channel is invalid.
    let bad_map = build_opus_init(&[0, 2, 0, 0, 0, 0, 0xbb, 0x80, 0, 0, 1, 1, 1, 0, 2]);
    assert_eq!(parse_init(&bad_map), Err(Error::InvalidFormat));

    // Valid family 1 dOps (2 channels, 1 coupled stream, channels [0, 1]) succeeds.
    let valid_f1 = build_opus_init(&[0, 2, 0, 0, 0, 0, 0xbb, 0x80, 0, 0, 1, 1, 1, 0, 1]);
    let parsed = parse_init(&valid_f1).expect("valid family 1 dOps");
    assert_eq!(parsed.track_count(), 1);

    // Oversized init rejected.
    let oversized = vec![0u8; MAX_INIT_BYTES + 1];
    assert_eq!(parse_init(&oversized), Err(Error::LimitExceeded));

    // size=0 moov crossing the init prefix window is rejected with LimitExceeded.
    let mut size_zero_cross = make_box(b"ftyp", b"iso5\0\0\0\x01iso5");
    size_zero_cross.extend_from_slice(&0u32.to_be_bytes());
    size_zero_cross.extend_from_slice(b"moov");
    size_zero_cross.resize(MAX_INIT_BYTES + 32, 0);
    assert_eq!(
        parse_init_prefix(&size_zero_cross),
        Err(Error::LimitExceeded)
    );
}

#[test]
fn round_trip_and_bounds_for_hevc_and_av1() {
    let hvcc = [
        0x01, 0x01, 0x60, 0x00, 0x00, 0x00, 0x90, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1e, 0xf0, 0x00,
        0xfc, 0xfd, 0xf8, 0xf8, 0x00, 0x00, 0x0f, 0x03, // header (23 bytes, 3 arrays)
        0xa0, 0x00, 0x01, 0x00, 0x04, 0x40, 0x01, 0x0c, 0x01, // VPS
        0xa1, 0x00, 0x01, 0x00, 0x04, 0x42, 0x01, 0x01, 0x01, // SPS
        0xa2, 0x00, 0x01, 0x00, 0x04, 0x44, 0x01, 0xc1, 0x72, // PPS
    ];
    let av1c = [
        0x81, 0x00, 0x0c, 0x00, 0x0a, 0x0a, 0x00, 0x00, 0x00, 0x03, 0xb4, 0xff, 0x70, 0x0b, 0xe0,
        0x01,
    ];
    for entry in [HevcSampleEntry::Hvc1, HevcSampleEntry::Hev1] {
        let init = Init::with_tracks(
            Some(VideoConfig::Hevc(Hevc {
                width: 1920,
                height: 1080,
                sample_entry: entry,
                hvcc: &hvcc,
            })),
            Some(AudioConfig::Opus { channels: 2 }),
            Presentation::Live,
        )
        .unwrap();
        let bytes = encode_init(&init);
        let parsed = parse_init(&bytes).unwrap();
        let vt = parsed.track(1).unwrap();
        assert_eq!((vt.width, vt.height), (1920, 1080));
        let TrackCodec::Hevc(hcfg) = vt.codec else {
            panic!("expected hevc");
        };
        let expected_cc = match entry {
            HevcSampleEntry::Hvc1 => *b"hvc1",
            HevcSampleEntry::Hev1 => *b"hev1",
        };
        assert_eq!(hcfg.sample_entry, expected_cc);
        assert_eq!(hcfg.profile_idc, 1);
        assert_eq!(hcfg.level_idc, 0x1e);
        assert_eq!(hcfg.nal_length_size, 4);
        assert_eq!(hcfg.vps, &[0x40, 0x01, 0x0c, 0x01]);
        assert_eq!(hcfg.sps, &[0x42, 0x01, 0x01, 0x01]);
        assert_eq!(hcfg.pps, &[0x44, 0x01, 0xc1, 0x72]);
        assert_eq!(hcfg.raw, &hvcc);
        assert!(matches!(
            parsed.track(2).unwrap().codec,
            TrackCodec::Opus(_)
        ));
    }

    let aac = Aac::new(48_000, 2).unwrap();
    let av1_init = Init::with_tracks(
        Some(VideoConfig::Av1(Av1 {
            width: 1280,
            height: 720,
            av1c: &av1c,
        })),
        Some(AudioConfig::Aac(aac)),
        Presentation::Recording {
            duration_ms: 42_000,
        },
    )
    .unwrap();
    let av1_bytes = encode_init(&av1_init);
    let parsed_av1 = parse_init(&av1_bytes).unwrap();
    assert_eq!(parsed_av1.mehd_duration, Some(42_000));
    let TrackCodec::Av1(acfg) = parsed_av1.track(1).unwrap().codec else {
        panic!("expected av1");
    };
    assert_eq!((acfg.width, acfg.height), (1280, 720));
    assert_eq!((acfg.seq_profile, acfg.seq_level_idx_0), (0, 0));
    assert_eq!(acfg.raw, &av1c);
    assert_eq!(acfg.config_obus, &av1c[4..]);

    // Refuses malformed hvcC / av1C configs.
    assert_eq!(
        Init::with_tracks(
            Some(VideoConfig::Hevc(Hevc {
                width: 1280,
                height: 720,
                sample_entry: HevcSampleEntry::Hvc1,
                hvcc: &hvcc[..22],
            })),
            None,
            Presentation::Live,
        )
        .unwrap_err(),
        Error::Config
    );
    assert_eq!(
        Init::with_tracks(
            Some(VideoConfig::Av1(Av1 {
                width: 1280,
                height: 720,
                av1c: &[0x80, 0, 0, 0, 0x0a],
            })),
            None,
            Presentation::Live,
        )
        .unwrap_err(),
        Error::Config
    );
    const {
        assert!(MAX_HVCC_ARRAYS >= 3);
        assert!(MAX_HVCC_NALUS_PER_ARRAY >= 1);
    }
}
