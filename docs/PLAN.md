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
| 3 | VIC-II text mode, raster interrupts, badlines, window | Boots to `READY.`; a typed BASIC program gives the right output | done |
| 4 | Sprites, scrolling, bitmap modes, collisions, joystick, `.prg` loading | Selected VICE test programs match their reference images; a few simple games are playable | done |
| 5 | SID voices, envelopes, approximate filter, audio output | Register-level tests pass; pitch is measured from rendered audio; a listening check | done |
| 6 | `.d64` images and cycle-level 1541 emulation | Standard loading works, then a selection of fast loaders | done |
| 7 | Accuracy: VIC-II and CIA edge cases, SID filter | The VICE test pass rate rises without regressions | done |

Phases 0-5 give the basic version. Phases 6-7 are open-ended.

## Verification

- **Every change:** unit tests, CPU suites and screen comparisons against approved images.
- **Compatibility list:** a table of test programs with pass/fail results, so regressions
  show up.
- **Hard bugs:** compare our CPU trace with VICE's to find the first cycle that differs.
- **By hand:** how games feel and sound, which tests can't fully cover.

## Needed from outside the repository

- **ROMs:** see the README. The disk drive also needs a 1541 ROM.
- **VICE:** optional, useful as a reference from phase 3.
- **Test suites:** `scripts/fetch-test-data.ps1` downloads them to `test-data/`, which
  Git ignores.

## Known CPU gaps

All 72 VICE programs in `crates/c64-core/tests/vice-cpu.txt` and all 39 in
`vice-interrupts.txt` pass. VICE's decimal mode programs aren't in the list: they take very long,
and the SingleStepTests cover the same ground.

- ANE and LXA depend on a constant that varies between real chips. For ANE we use 0xEF, or 0xEE
  just after RDY held the CPU, as VICE's documentation recommends. For LXA it is always 0xEE.

## Known VIC-II gaps

162 of the 168 VICE programs in `crates/c64-core/tests/vice-vicii.txt` pass. In the other six, the
reference picture disagrees with the program, another program or the 6569:

- `videomode-w`: the picture has the KERNAL's colours where the program sets its own.
- `videomode-v` and `-y`: the same mode change in the same state looks different in each, by one
  pixel. We follow `-v`, which four more programs agree with. `-v` also has a character that no
  byte in multicolour mode can give.
- `videomode-x`: two pixels show a byte of the test's own code, with another value than it has.
- `colorfetchbug/main`: expects the normal idle address where a badline starts, but `vsp-tester`
  needs a disturbed one.
- `test-136-2a`: its readme says that the picture is right for the newer 8565, not for the 6569.

Only the PAL 6569 is modelled. The later 8565 differs in some of these details, and even chips of
the same type vary by a pixel in how fast the mode changes.

## Known SID gaps

Only the 6581 is modelled. 95 of the 100 VICE programs in `crates/c64-core/tests/vice-sid.txt`
pass.

- The other 5, in `vice-sid-failing.txt`, change the noise register through combined waveforms and
  the test bit, which hardly any program does.
- Combined waveforms come from a model of how the bits pull each other down, fitted to the recordings
  in `resid-test/oscsample0-6581wf*.dat` and `oscsample1-*` (VICE test programs). It gives the
  recorded value for 98.9% of the oscillator positions with triangle and pulse, and at least 99.7%
  with the others. Chips differ from each other here.
- The filter follows the circuit in the reSID project's documentation: the resonance and volume
  resistors, the cutoff transistors that loud signals open further, and the uneven converters. The
  cutoff curve is one measured chip. How far the amplifiers swing and how much they damp the
  resonance are estimates, and nothing here was compared with recordings of a real filter.
- The paddle inputs always read as not connected.

## Known disk drive gaps

45 of the 46 VICE programs in `crates/c64-core/tests/vice-drive.txt` pass. VICE's long-running
`1541-testsuite` and the tests that need `.p64` images are not in the list. These loaders were also
tried by hand: Krill's loader (r194 test disk), and Covert Bitops' loader examples and game
framework.

- `drive-emu-check`: the head moves at once, while a real one takes time to settle.
- Copy protections that depend on weak bits, or on exact speed changes within a track, won't work.
- `.g64` images can't be written to.
- There is one drive, always number 8.
- The VIAs' shift registers and handshake outputs are only partly modelled. A 1541 doesn't use
  them.

## Known CIA and memory gaps

VICE's CIA programs are in `crates/c64-core/tests/vice-cia.txt`; the ones that fail are in
`vice-cia-failing.txt`:

- `dd0dtest` (2): instructions that read and write the interrupt register in the very cycle an
  interrupt happens.
- `cia-sdr-icr` (20): the serial register with timer A at its fastest settings.

Also:

- The serial register's CNT and SP pins aren't modelled, so it can't exchange data with devices.
- 6526 chips from one batch (marked 4485) behave differently. They aren't modelled.

## Known cartridge gaps

VICE's cartridge programs for the supported types are in `crates/c64-core/tests/vice-carts.txt`;
all of them pass.

- Retro Replay, Super Snapshot, Expert, GMod and many rarer types aren't supported. They give an
  error.
- The bank switching of game cartridges and of the Final Cartridge III, and the freeze button,
  follow the descriptions in the VICE manual. They are tested with made-up ROMs, not with real
  ones.
- An EasyFlash erases and programs its flash memory at once, while a real one takes time.

## Known app gaps

- Fullscreen and dropping files work only on Windows.
- A new version of the emulator refuses saved states if the machine's internals changed.
- A state doesn't include the disk. If a program writes to a disk after an older state was loaded,
  the drive may use its outdated notes about which blocks are free.

## Known tape gaps

- Tapes only play. Recording isn't supported.
- The time the motor takes to start and stop is an estimate.
- There is no public test suite for tapes. The test saves a program with the original KERNAL and
  loads the recorded signal again. Fast loaders were only tried by hand, with six tapes from
  Martin Piper's C64Public repository, which all worked.
