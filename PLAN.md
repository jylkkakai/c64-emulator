# C64 emulator plan

Each phase ends with a check that must pass before the next one starts.

## Design

- **Machine:** PAL C64 first (63 cycles x 312 lines, about 985 kHz), NTSC later.
- **`c64-core`:** all the chips, with no window, audio or file code. Deterministic:
  the same input always gives the same frames.
- **Frontend:** a thin desktop app for the window, sound and input (added in phase 3).
- **`c64-headless`:** runs a program for N cycles, then dumps memory or a trace, and
  later the screen.
- Everything is stepped one clock cycle at a time. One machine struct owns the chips and
  passes the bus into the CPU on each cycle.

## Phases

| # | Build | Done when | Status |
|---|---|---|---|
| 0 | Rust setup, project skeleton, headless runner | `cargo test` runs | done |
| 1 | Cycle-stepped 6510 core, including illegal opcodes | Dormann's functional test and the SingleStepTests per-cycle bus checks pass | done |
| 2 | 6510 I/O port, memory banking, CIA timers and interrupts, keyboard matrix | Unit tests cover all banking modes; the CPU and basic CIA parts of the Lorenz suite pass | done |
| 3 | VIC-II text mode, raster interrupts, badlines, window | Boots to `READY.`; a typed BASIC program gives the right output | |
| 4 | Sprites, scrolling, bitmap modes, collisions, joystick, `.prg` loading | Selected VICE test programs match their reference images; a few simple games are playable | |
| 5 | SID voices, envelopes, approximate filter, audio output | Register-level tests pass; pitch is measured from rendered audio; a listening check | |
| 6 | `.d64` images and cycle-level 1541 emulation | Standard loading works, then a selection of fast loaders | |
| 7 | Accuracy: VIC-II and CIA edge cases, SID filter | The VICE test pass rate rises without regressions | |

Phases 0-5 give the basic version. Phases 6-7 are open-ended.

## Verification

- **Every change:** unit tests, CPU suites and screen comparisons against approved images.
- **Compatibility list:** a table of test programs with pass/fail results, so regressions
  show up.
- **Hard bugs:** compare our CPU trace with VICE's to find the first cycle that differs.
- **By hand:** how games feel and sound, which tests can't fully cover.

## Needed from outside the repository

- **ROMs:** BASIC, KERNAL and character ROMs from phase 3 (one Lorenz
  test, `mmufetch`, also needs them), plus a 1541 ROM for phase 6. They go in `roms/`, which Git ignores.
- **VICE:** optional, useful as a reference from phase 3.
- **Test suites:** `scripts/fetch-test-data.ps1` downloads them to `test-data/`, which
  Git ignores.

## Known CPU gaps (for phase 7)

The phase 1 suites can't check these, so they need C64-specific tests:

- SHA, SHX, SHY and TAS behave differently when RDY stops the CPU at the wrong moment.
  This isn't modelled.
- ANE and LXA depend on a constant that varies between real chips. We use 0xEE.
- Interrupts arriving while RDY holds the CPU are sampled on every held cycle. That is
  untested against real C64 behaviour.

## Known CIA and memory gaps

- The VIC-II is a placeholder with registers and a raster counter, until phase 3.
- The old CIA loses a timer B interrupt if its interrupt register is read at just the wrong
  moment. This isn't modelled.
- The serial register only produces its completion interrupt; the CNT and SP pins aren't
  modelled.
- The time-of-day clock has only our own unit tests behind it.
- Cartridges work without bank switching only.

## Commands

```
powershell -ExecutionPolicy Bypass -File scripts/fetch-test-data.ps1   # once, about 1.2 GB
cargo test
cargo run -p c64-headless -- --load FILE@ADDR --pc ADDR --until-trap --trace
```
