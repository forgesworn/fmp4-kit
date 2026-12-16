# Comparison with Sapflow's current fMP4 writer

See the [M4 Max repeat](comparison/M4.md) for per-part latency, process CPU
and the comparison with the concurrent 128 KiB socket results below.

Local prototype run on 16 December 2026. The baseline calls the public
`sapflow_hls::fmp4` functions using `mp4-atom` 0.16.2, including Sapflow's
existing direct payload copy. The candidate calls `Fragment::new` and
`to_vec`, then returns the same owned `Bytes` type from the comparison harness.
Both start with prepared sample descriptors over the same compressed payloads.
Sapflow builds the movie fragment metadata twice to resolve offsets. The kit
checks sizes arithmetically and emits each header once.

## Findings

The strongest signal is on small audio parts. The large keyframe results vary
widely. For mixed parts the median saving was about 0.70 microseconds per part.
This is writer time only. It cannot establish a change in live latency, CPU
use across the server, recording reliability or device battery life.

Each cell reports the median of eight rounds in nanoseconds, with the range
of those rounds in brackets. Lower is better. Means come from a timed batch.
The p99 values come from a separate per-call pass and include clock overhead.

| Workload | Bytes | Sapflow mean | Kit mean | Kit lower in pairs | Sapflow p99 | Kit p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One small AAC unit | 144 | 462.5 [446, 659] | 40.5 [40, 43] | 8/8 | 542 [500, 1416] | 84 [84, 84] |
| Ten AAC units | 3456 | 727.5 [704, 1226] | 134 [130, 152] | 8/8 | 854.5 [792, 2292] | 208 [167, 209] |
| Mixed AVC and AAC | 66116 | 1869 [1746, 2784] | 1173.5 [946, 2331] | 8/8 | 6396 [2167, 23833] | 1312.5 [1250, 4208] |
| Large keyframe | 691744 | 20024 [16643, 33594] | 19513 [14764, 30482] | 5/8 | 90687.5 [44375, 224417] | 42833.5 [27375, 101125] |
| Mixed with roll and final trim | 66144 | 1909 [1876, 2010] | 1046 [1015, 1127] | 8/8 | 2646 [2333, 8959] | 1291.5 [1167, 1416] |

Apple M1, 16 GiB, macOS arm64, Rust 1.94.1, optimised with thin LTO and one
codegen unit. High background load throughout, one-minute average 108.4 to
112.5 at the run boundaries. Short calls are close to timer resolution.
Repeat on a quiet M4 before making performance claims. Neither phone nor
network playback was exercised.

## Correctness

- 57 initialisation pairs matched byte for byte, including edited audio,
  video offsets and durations beyond 32 bits.
- 4862 generated fragment pairs matched. Coverage includes both track
  orders, empty individual runs, single entries, signed offsets, wide
  timestamps, roll groups and final duration overrides. Reassembling the
  borrowed payload slices after the header also matched.
- Before timing, 2000 full outputs per workload matched for every sequence.
- An independent generated AVC and AAC fixture matched the Sapflow init
  and five fragments. FFprobe counted five video frames and 48 AAC frames.
  FFmpeg 8.0.1 decoded both tracks to identical SHA-256 hashes compared with
  their respective elementary streams. The first fixture check stopped at
  an assumed count of 47 AAC frames. The successful run checks every source
  frame against the decoded output using the independently measured count.
- No timing pairs were discarded. The initial inspection executable needed
  Rust thin LTO to link the baseline's bitcode. The comparison uses it for
  both writers.

## Reproduction

With `fmp4-kit` and `sapflow` as sibling directories, cached Sapflow
dependencies, Python 3, Rust and optionally FFmpeg with libx264 and FFprobe,
run from the kit root.

```sh
python3 -B comparison/run.py --media --bench
```

Omit `--media` to skip the codec fixture or `--bench` to skip timings.
The harness builds each crate in its existing target directory and links
them into one process. Generation, sample descriptor preparation, byte
checks and sorting are outside the timed sections. Each round rotates the
first writer and warms it for 64 calls before measuring 2000 complete calls
and drops per pass. All timing fixtures are synthetic byte patterns.
Input conversion, real codecs, file and network operations are outside this
measurement. The optional borrowed output path is checked for bytes only.

| Input | SHA-256 or Git revision |
| --- | --- |
| Sapflow HEAD | `3e751a1530081ea6004f40fda3eb64b64933dd00` |
| Sapflow fmp4.rs | `c66b7537a75d852521159b5ed3dbda70cc90cdfd475d458e5504641c25a15648` |
| Sapflow Cargo.lock | `e8e5c929a138c766cccf3c66a453b931e69ca9876999078d0f60e3c6bfe7bf81` |
| Existing local sapflow-core limits.rs | `a60ca88161fce207e70be4e92483fe7a8aa32f5a7ff6d526a9a77737d1200be6` |
| Prototype and comparison source as hashed by run.py | `91690583f7e4de33c82921a138dc9f3325f3fd8a183ac197d61f56dbfb72871e` |
| Comparison executable | `96d60fef090696859643a3b046a1d2dcfb462f9f737c1752e7e8a85dc44717fe` |

Sapflow had pre-existing local changes, including the limits file above.
Its HLS source and lockfile matched HEAD. No Sapflow edits were needed.

## Paired round statistics

Each entry is Sapflow/kit in nanoseconds, ordered by round. Sapflow ran first
in the odd-numbered rounds. These are aggregate statistics only.

| Case | Metric | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| single-aac | Mean | 462/41 | 508/41 | 463/40 | 446/43 | 471/40 | 659/40 | 450/40 | 460/43 |
| single-aac | p99 | 542/84 | 542/84 | 1416/84 | 542/84 | 542/84 | 542/84 | 500/84 | 542/84 |
| audio | Mean | 704/152 | 724/135 | 1226/133 | 830/134 | 712/131 | 725/130 | 730/135 | 800/134 |
| audio | p99 | 834/209 | 875/208 | 1375/167 | 833/167 | 875/208 | 792/167 | 2292/208 | 792/208 |
| mixed | Mean | 1746/1322 | 2602/2331 | 2653/1505 | 2784/1039 | 1909/1241 | 1829/1106 | 1813/946 | 1799/1013 |
| mixed | p99 | 23833/1667 | 6625/4208 | 22000/1458 | 6167/1250 | 6792/1250 | 2250/1250 | 2167/1250 | 2291/1375 |
| large-idr | Mean | 26066/14764 | 17039/15261 | 17390/19684 | 33594/20112 | 21851/22369 | 16643/30482 | 20418/19342 | 19630/15838 |
| large-idr | p99 | 90000/36125 | 91375/30833 | 190375/27375 | 224417/49125 | 82167/60209 | 133583/76792 | 49375/101125 | 44375/36542 |
| edited | Mean | 1956/1057 | 1911/1033 | 1876/1015 | 1907/1127 | 1876/1023 | 2010/1085 | 1942/1035 | 1885/1068 |
| edited | p99 | 6583/1375 | 2709/1333 | 2584/1208 | 2500/1334 | 2708/1209 | 8959/1416 | 2333/1167 | 2333/1250 |

## Resumable output and local delivery, 16 December 2026

The earlier writer timings above describe the first prototype revision.
This second comparison includes the resumable cursor. It measures complete
local delivery including checking received bytes. Its values cannot be compared
directly with the earlier encoding-only timings.

Run `python3 -B comparison/run.py --media --delivery` on macOS or Linux with
the same prerequisites. The Sapflow revision, writer and lockfile were unchanged.
The second prototype and comparison source digest was
`4c7ff1be7194977ad40c3635639f5d3d6e40e11959c1d62f26792b26c39c751f`.
The executable digest was
`6b520496582a8ec25862c7b3f4c0e810384fb8a107cb62b14ffc5f14b62d5ab0`.

All 57 initialisation and 4862 generated fragment comparisons passed, including
resuming the latter in short chunks. The generated AVC and AAC media check
reproduced the same decoded video and audio hashes as the source streams.

A connected Unix socket pair carried each generated part. The receiver verified
every byte against Sapflow's output, including a different sequence number for
each part in a batch, and acknowledged the batch. A final read checked for
trailing data. The six rounds used all permutations of the three writers.
Each batch followed eight warm-up parts, also verified. There were 24,336
verified parts including warm-ups, totalling 855,524,160 bytes, with no dropped
rounds. The comparison used Rust 1.94.1 on the same M1 with heavy background
load, one-minute average 135.3 at both boundaries.

- **Sapflow** creates an owned part and writes it to the socket.
- **Reused** calls the kit's `write_into` with a preallocated full-size buffer.
- **Vectored** writes a header in preallocated storage and sends the samples
  directly from their original buffers. This avoids the user-space assembly
  copy. The test does not measure kernel copies.

Median of the six batch means in microseconds per part, rounded to two places.

| Input | Parts per timed batch | Sapflow | Reused | Vectored |
| --- | ---: | ---: | ---: | ---: |
| Single AAC | 512 | 2.69 | 0.96 | 1.06 |
| Ten AAC | 512 | 1.80 | 1.35 | 2.12 |
| Mixed | 128 | 43.80 | 46.54 | 53.14 |
| Large keyframe | 32 | 513.82 | 500.90 | 382.30 |
| Edited | 128 | 47.29 | 43.15 | 49.94 |

Reusing the buffer beat Sapflow in all six audio rounds for both audio sizes.
Vectored output beat Sapflow in five large-keyframe rounds but had a 2.08 ms
outlier in the third. For ordinary mixed parts both kit paths had higher
medians than Sapflow. Keep both paths explicit. Measure on an idle host and
through the actual HTTP, TLS or recording sink before choosing a policy.
This run cannot establish live viewer latency or tail latency.

Batch means in nanoseconds, in Sapflow/Reused/Vectored order.

| Input | 1 | 2 | 3 | 4 | 5 | 6 |
| --- | --- | --- | --- | --- | --- | --- |
| single-aac | 4205/1658/4239 | 2651/952/3586 | 1428/768/917 | 2732/735/943 | 2948/960/863 | 1614/972/1186 |
| audio | 3703/1348/2067 | 2497/1626/2375 | 1798/1355/2171 | 1768/1101/2169 | 1794/1136/2068 | 1781/1563/2067 |
| mixed | 36644/37055/57840 | 43113/36053/37154 | 34824/58561/48888 | 44495/52716/39554 | 48027/69719/57845 | 52110/40369/57390 |
| large-idr | 396604/356871/333725 | 595292/746829/407321 | 508993/423420/2079233 | 557566/482057/371115 | 518641/519752/393475 | 373858/534678/370000 |
| edited | 36416/45190/50837 | 63362/38430/36466 | 44809/42385/40307 | 43212/115705/49041 | 49769/40276/106858 | 119363/43914/60672 |

## Mixed audio and video

On 16 December 2026 the revised writer reused the preflight offset for the
second non-empty track and emitted each 16-byte sample entry in a single
output operation. The new `parts_with_packed_audio` path coalesces only the
AAC payloads. It keeps the six video samples borrowed and uses 3,616 bytes
of scratch for the 416-byte header and ten 320-byte AAC units. The 20,000-byte
keyframe and five 8,500-byte frames account for the other 62,500 bytes.
Every writer emits the same 66,116 bytes in the same order.

**Choice of path.** Use owned output where Sapflow retains a contiguous
`Bytes`. Use the packed cursor if the sink benefits from fewer slices. An
eight-buffer test sink needed one call instead of three. The fully borrowed
cursor uses less scratch and was close to packed delivery on this Mac.
There is no automatic dispatch. The 128 KiB concurrent result favoured Sapflow.
Choose the buffer budget and write strategy together on the intended host.
Larger buffers consume memory per connection and can queue more media.

### Reproduce

```sh
python3 -Bu comparison/run.py --media --mixed --delivery --bench
python3 -Bu comparison/run.py --mixed
```

The two mixed runs below used the same executable. The repeat called
`mixed()` in `comparison/run.py` directly to reuse it. Apple M1, macOS arm64,
Rust 1.94.1 and the Sapflow inputs in the first table of hashes above. The
kit and harness digest was
`9df0a692fc72a69f6f9a615ac012cac6dda028d94fadca82112e1236f16f7d4a`.
The binary digest was
`1b7996f0ca8846cea5b8a1e37e7f91a1b3222ef13a98da79a446beafb469735d`.
One-minute load averages were 20.1 to 20.1 and 18.4 to 20.2. Results below
include every timed round from those runs. The earlier exploratory timings
used a different executable and are separate.

### Writer and individual costs

The original eight-pair `--bench` test on the revised kit measured median
mixed batch means of 2,106.5 ns for Sapflow and 1,041.5 ns for the kit.
The kit's owned output was quicker in all eight pairs. Median per-call p99
was 4,520.5 ns and 1,438 ns respectively, lower in seven pairs. One kit
round reached 13,750 ns p99. The edited recording case, including final
audio trim, measured 2,065 ns and 1,140 ns with eight lower kit means.

The additional `--mixed` test checked 4,096 sequences before timing, then
rotated six stages forward and in reverse. Each timed batch of 4,096 followed
128 warm-ups. These are medians of 24 batch means in nanoseconds per part.
Only the first three rows materialise a complete contiguous fragment.
The last three rows measure independent operations and do not add up to a total.

| Operation | Median | Range | Lower than Sapflow |
| --- | ---: | ---: | ---: |
| Sapflow owned | 3,221 | 1,896 to 7,688 | |
| Kit owned | 1,434 | 1,051 to 3,841 | 21/24 |
| Reused output | 1,574 | 1,005 to 4,174 | 22/24 |
| Prepare packed cursor, before I/O | 122.5 | 116 to 360 | |
| Preflight and header alone | 65 | 60 to 601 | |
| Media copy alone | 1,413 | 932 to 3,311 | |

A separate local check compared the kit with its parent `925ee2f` in one
process. The same prepared mixed samples went through both builds with
optimisation level 3, one codegen unit and thin LTO. Two runs of 64 alternating
pairs used 64 warm-ups and batches of 16,384 headers or 512 full outputs.
The revised header was faster in 87/128 pairs, with medians of 89 vs 116.5 ns
and 75 vs 91 ns. Reused and owned output won 75 and 67 pairs respectively.
The substantial owned-output advantage over Sapflow was already present
before this revision. Grouping entire box prefixes in a further experiment
gave no consistent full-output improvement and was left out.

### Socket delivery

Each of the five paths sent 128 parts after eight warm-ups per batch. Every
byte was checked, including changing sequence numbers and a trailing-data
check. Each path occupied each position twice per ten rounds. The three
socket profiles ran forward then backward, giving 20 rounds per profile per
run. In total 81,600 parts including warm-ups passed across both mixed runs,
carrying 5,395,065,600 verified bytes. No media files are retained.

The default local socket accepted 8,192 bytes of the first non-blocking
66,116-byte probe. With 131,072-byte send and receive buffers it accepted
the entire probe. Only the private socket pair was configured. The concurrent
test includes a verified reader on another thread and a batch acknowledgement.
The serial test sends one part and reads and verifies it immediately on the
same thread. It removes the hand-off to another thread and needs room for a
complete part. All writers within a profile get the same buffers.

Each value is the median of 40 batch means in microseconds per part. Counts
in brackets show paired rounds faster than Sapflow.

| Reader and socket capacity | Sapflow | Kit owned | Reused | Borrowed | Packed AAC |
| --- | ---: | ---: | ---: | ---: | ---: |
| Concurrent, 8 KiB | 118.74 | 112.72 (23) | 112.54 (21) | 108.43 (22) | 109.23 (24) |
| Concurrent, 128 KiB | 7.88 | 10.37 (19) | 11.42 (19) | 11.73 (15) | 12.20 (15) |
| Serial, 128 KiB | 10.24 | 9.25 (35) | 9.33 (38) | 8.08 (38) | 8.00 (35) |

On the serial test the packed cursor beat the borrowed one in 23/40 pairs.
Its clearest advantage is the reduced descriptor count. On the default
concurrent socket the packed median moved from 53.39 to 127.16 µs between
runs, while Sapflow moved from 79.96 to 124.45 µs. An earlier exploratory
run gave 62.81 and 95.98 µs respectively. This variation makes concurrent
results unsuitable for a blanket speed claim. These synthetic local tests
do not measure viewer latency, TLS, recording I/O or device behaviour.

All 57 initialisations and 4,862 generated fragments matched Sapflow,
including both cursor paths with partial progress. The generated AVC/AAC
fixture used packed output for the file. FFmpeg 8.0.1 decoded five video
frames and 48 audio frames with the same per-track SHA-256 digests as
the elementary streams.
