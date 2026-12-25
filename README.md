# C64 emulator

A Commodore 64 emulator in Rust, stepped one clock cycle at a time. It models a PAL machine.

**Status:** early development. The CPU, memory banking, CIA chips and keyboard matrix work and
are tested. There is no picture, sound or window yet, so it can't run games. See the
[plan](docs/PLAN.md) for the phases, their status and the known gaps.

## Layout

| Path | Contents |
|---|---|
| `crates/c64-core` | The chips and the machine, with no window, audio or file code |
| `crates/c64-headless` | Command-line runner; for now only a CPU with 64 KiB of RAM |
| `docs` | Project documentation |
| `scripts` | Development scripts |
| `roms`, `test-data` | Your ROM images and the downloaded test suites; Git ignores both |

## Building and testing

You need [Rust](https://rustup.rs) and Git. The download script is for Windows PowerShell.

```
powershell -ExecutionPolicy Bypass -File scripts/fetch-test-data.ps1
cargo test
```

The script downloads the test suites, about 1.2 GB unpacked, and is only needed once. The
CPU and Lorenz tests fail without them. A full test run takes about a minute.

The tests use:

- [SingleStepTests](https://github.com/SingleStepTests/65x02): every CPU bus access, for all
  256 opcodes
- [Klaus Dormann's 6502 functional test](https://github.com/Klaus2m5/6502_65C02_functional_tests)
- Wolfgang Lorenz's C64 Emulator Test Suite, from the
  [VICE](https://vice-emu.sourceforge.io) project

## Headless runner

```
cargo run -p c64-headless -- --load program.bin@1000 --pc 1000 --until-trap --trace
```

Addresses are hexadecimal. Run it with an unknown option, such as `--help`, to list them all.

## ROMs

The original ROMs are copyrighted and not included. Nothing needs them yet. From phase 3, put
your own copies in `roms`:

| File | Size |
|---|---|
| `basic.bin` | 8,192 bytes |
| `kernal.bin` | 8,192 bytes |
| `chargen.bin` | 4,096 bytes |
