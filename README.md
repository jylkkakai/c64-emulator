# C64 emulator

A Commodore 64 emulator in Rust, stepped one clock cycle at a time. It models a PAL machine.

**Status:** early development. It boots to BASIC in a window, and you can type and run programs.
There are no sprites, graphics modes, sound or program loading yet, so it can't run games. See
the [plan](docs/PLAN.md) for the phases, their status and the known gaps.

## Layout

| Path | Contents |
|---|---|
| `crates/c64-app` | The emulator in a window |
| `crates/c64-core` | The chips and the machine, with no window, audio or file code |
| `crates/c64-files` | Loading ROMs and saving pictures |
| `crates/c64-headless` | Command-line runner for tests and debugging |
| `docs` | Project documentation |
| `scripts` | Development scripts |
| `roms`, `test-data` | Your ROM images and the downloaded test suites; Git ignores both |

## Running

You need [Rust](https://rustup.rs) and ROM images. This downloads the open-source ones and starts
the emulator:

```
powershell -ExecutionPolicy Bypass -File scripts/fetch-open-roms.ps1
cargo run --release -p c64-app
```

The keyboard is mapped by position, so SHIFT+2 types a quote, as on the C64. Special keys:

| PC | C64 |
|---|---|
| Esc | RUN/STOP |
| Page Up | RESTORE |
| Tab | CTRL |
| Left Ctrl | Commodore key |
| ` | Left arrow |
| Delete | Up arrow |
| Insert | Pound |
| F12 | Reset the machine |

## ROMs

The emulator reads `basic.bin` (8,192 bytes), `kernal.bin` (8,192 bytes) and `chargen.bin`
(4,096 bytes) from `roms`. If they aren't there, it uses the MEGA65 project's
[Open ROMs](https://github.com/MEGA65/open-roms) from `roms/open`. Those can't do calculations in
BASIC yet and are less compatible.

The original ROMs are copyrighted and not included. Use `--roms FOLDER` for another folder.

## Testing

This also needs Git. The scripts are for Windows PowerShell.

```
powershell -ExecutionPolicy Bypass -File scripts/fetch-open-roms.ps1
powershell -ExecutionPolicy Bypass -File scripts/fetch-test-data.ps1
cargo test --workspace
```

The scripts are only needed once, and the test suites take about 1.2 GB unpacked. Tests fail
without those files, except the few that need the original ROMs, which are skipped. A full run
takes about two minutes.

The tests use:

- [SingleStepTests](https://github.com/SingleStepTests/65x02): every CPU bus access, for all
  256 opcodes
- [Klaus Dormann's 6502 functional test](https://github.com/Klaus2m5/6502_65C02_functional_tests)
- Wolfgang Lorenz's C64 Emulator Test Suite, from the
  [VICE](https://vice-emu.sourceforge.io) project

## Headless runner

Boot, type a command, and save the picture (the calculation needs the original ROMs):

```
cargo run -p c64-headless -- c64 --frames 200 --type 'print 6*7\n' --frames 20 --text --screenshot screen.png
```

Run a program on a bare CPU with 64 KiB of RAM:

```
cargo run -p c64-headless -- --load program.bin@1000 --pc 1000 --until-trap --trace
```

Addresses are hexadecimal. Run it with an unknown option, such as `--help`, to list them all.
