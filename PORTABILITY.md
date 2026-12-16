# Platform coverage

The same safe Rust writer supplies every build. All fields use explicit big-endian
wire encodings. `core` builds use caller storage. The default `alloc` feature adds
owned buffers, which require an allocator in the final application. Neither
mode pulls in a third-party crate.

## Local verification on 16 December 2026

Rust 1.94.1 on Apple M1. The source digest printed by the target script was
`65a8cff98af571b2d0bdb3dea83fd37664980e4854d29145457cfef938e72505`.
Each cell covers both feature modes. A compile result means an optimised
object and Rust library were emitted. It establishes neither final application
linking nor the performance of the target device.

| Family | Targets | Additional build | Execution evidence |
| --- | --- | --- | --- |
| macOS | Apple ARM64 | Apple M1 | Ten shared wire checks ran in both baseline modes |
| iOS | ARM64 device and ARM64 simulator | | Compiled |
| Android | ARM64, ARMv7, x86, x86-64 | | Compiled |
| GNU/Linux | ARM64, i686, x86-64 | x86-64-v3 | Compiled |
| Windows GNU | x86-64 | x86-64-v3 | Compiled |
| Bare metal | Thumb v7E-M | | Compiled |
| WebAssembly | wasm32-unknown-unknown | SIMD128 | Ten shared checks ran in Node in all four builds |
| RISC-V | RV32IMAC bare metal and RV64GC Linux | | Compiled |

There were 30 baseline and eight additional builds. The installed-target run
covered 34. The other four used the matching RISC-V core, alloc and compiler
libraries from temporary Rust distribution components. Their SHA-256 values
were checked against the installed toolchain manifest. Both staging areas
were removed. No system toolchain was changed.

The native socket adapter also passed tests for short writes, interruptions,
would-block, invalid counts, a closed pipe and zero progress. The mixed
fixture needed one call through a simulated eight-buffer sink with packed
audio and three with fully borrowed samples. Native Cargo tests covered
the release build and the allocator-free debug build. The test harness
itself uses the standard library.

## Reproduce

The target list is maintained in [check-targets.py](scripts/check-targets.py).
The script checks the dependency graph, emits an object and a linkable Rust
library, and deletes its own scratch after each build. It executes the same
wire assertions on the baseline host and in Node for both Wasm variants.
Use a toolchain with the named targets installed. The commands below do not
install components.

```sh
python3 -B scripts/check-targets.py --list
python3 -B scripts/check-targets.py --installed
python3 -B scripts/check-targets.py --target wasm32-unknown-unknown
python3 -B scripts/check-targets.py
```

The default run requires all 15 targets. The explicit installed-only run lists
any omissions. For an application build use the corresponding target triple,
for example

```sh
cargo build --locked --offline --release --target aarch64-unknown-linux-gnu
cargo build --locked --offline --release --target thumbv7em-none-eabi --no-default-features
```

The [workflow](.github/workflows/check.yml) provisions the full cross-target
list and schedules native Cargo tests on Linux x86-64 and ARM64, macOS and
Windows. See [workflow runs](https://github.com/forgesworn/fmp4-kit/actions) for results. The Windows hosted job uses the host's
native toolchain in addition to the separate Windows GNU compile probe.

The CPU-specific builds are separate compiler probes. The application should
ship baseline builds until a repeatable comparison on supported hardware
justifies a specialised path. No hand-written assembly, runtime CPU detection
or automatic selection is included. Keep the baseline available and compare
the complete output and transport behaviour before adopting acceleration.
