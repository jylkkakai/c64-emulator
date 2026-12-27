# C64 emulator

A Commodore 64 emulator in Rust, stepped one clock cycle at a time. It models the
original C64 and the later C64C, both the European (PAL) and the North American (NTSC) machine.

**Status:** in development. It boots to BASIC, loads `.prg` files, disks, tapes and cartridges, and
runs games with sound and a joystick on the keyboard. See the [plan](docs/PLAN.md) for the phases,
their status and the known gaps.

## Layout

| Path | Contents |
|---|---|
| `crates/c64-app` | The emulator in a window |
| `crates/c64-core` | The chips and the machine, with no window, audio or file code |
| `crates/c64-files` | Loading ROMs and `.t64` files, saving pictures and sound |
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

To load and start a program, add its name:

```
cargo run --release -p c64-app -- game.prg
```

The same works with disk images (`.d64` and `.g64`), if the drive's ROM is there (see
[ROMs](#roms)). The emulator loads and runs the first program, at the speed of a real 1541, so
expect to wait. For games on several disks, list them all and press Page Down to change disks:

```
cargo run --release -p c64-app -- side1.d64 side2.d64
```

The title bar shows `[disk]` while the drive's light is on. What programs save goes back into the
disk's file when you change disks or close the window. `.d64` files with error information and
read-only files are write-protected, so make a file read-only if nothing should change it.

To save on a new disk, press Alt+8. This creates an empty, formatted disk file next to the game,
`disk1.d64` or the first free number after it, and puts it in the drive. Page Down then switches
between it and the other disks.

Some programs can use a second drive, with device number 9. Each `--drive9` adds a disk for it:

```
cargo run --release -p c64-app -- --drive9 data.d64 program.d64
```

Shift+Page Down changes the disk in drive 9, and Alt+9 creates a new one for it. Leave the second drive out when you don't need it: as on
a real C64, some fast loaders only work with one drive.

Tapes are `.tap` files. They load as slowly as on a real C64, so press Alt+W for full speed:

```
cargo run --release -p c64-app -- game.tap
```

The title bar shows how far the tape has played. `.t64` files aren't recordings but contain plain
programs, and start at once.

To save on tape, press Alt+1 for a new, empty tape, which is a file next to the game called `tape1.tap`
or the first free number after it. When the C64 asks you to press RECORD and PLAY, press Alt+C, and
Alt+P when it is done. To load it again, rewind it first with Alt+R. Recording replaces what is at that
place on the tape, also on your game tapes, unless their files are read-only.

Cartridges are `.crt` files:

```
cargo run --release -p c64-app -- game.crt
```

You can add disks, tapes or a program after it. With a cartridge, disks and tapes are only put in,
so load from them yourself. These types work:

- Games: plain 8K, 16K and Ultimax cartridges, Ocean, Magic Desk (also 16K banks), System 3 and
  C64GS, Fun Play, Super Games, Dinamic, Zaxxon
- EasyFlash; what a program writes to its flash memory goes back into the `.crt` file when you
  close the window
- Tools: Action Replay, Nordic Power and Atomic Power, Final Cartridge III, Epyx FastLoad,
  Simons' BASIC

You can also drop files on the window. The emulator then starts over with those files. Hold Shift
while dropping disks or tapes to only put them in, for a game that is already running, or Ctrl to put
disks in drive 9, which is connected if it wasn't yet.

Alt+S saves the machine's state, and Alt+L goes back to it, also after closing the emulator. The
state is kept next to the game, as `game.d64.state` for example, and each save replaces the last.
It holds no ROMs, cartridge or disk contents, so start the emulator with the same files before
loading it, and with the second drive if it had one. What a game saved on its disk stays there when you load an older state.
A newer version of the emulator may refuse states that an older one saved.

Add `--c64c` for a C64C, whose later chips (VIC-II 8565, SID 8580 and CIA 6526A) differ in details:

```
cargo run --release -p c64-app -- --c64c game.d64
```

You will mostly hear it: the filter is cleaner, and sampled speech and drums that use the volume
register are very quiet, as on the real one. A saved state brings its own chips with it.

Add `--ntsc` for a North American machine, for programs made for that market. It draws 60 pictures a
second instead of 50, so European games run a fifth too fast on it, and some won't work at all. It can be
combined with `--c64c`.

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
| Page Down | Insert the next disk or tape |
| Shift+Page Down | Insert the next disk in drive 9 |
| End | Freeze button of an Action Replay or similar cartridge |
| F11 | Sound off or on |
| F12 | Reset the machine |
| Alt+S, Alt+L | Save or load the machine's state (left Alt) |
| Alt+8, Alt+9 | Put a new, empty disk in drive 8 or 9 |
| Alt+M | Plug in a mouse, paddles, or neither |
| Alt+W | Full speed without sound, or back to normal |
| Alt+P | Play or stop the tape |
| Alt+C | Record on the tape, or stop |
| Alt+1 | Put in a new, empty tape |
| Alt+R | Rewind the tape to its beginning |
| Alt+Left, Alt+Right | Wind the tape by 10 seconds |
| Alt+Enter | Fullscreen on or off (left Alt) |

The numeric keypad is a joystick, with 0, 5 or right Ctrl as the fire button. The window title
shows its settings:

| PC | Effect |
|---|---|
| F9 | Use the arrow keys as joystick too, or stop doing so |
| F10 | Move the joystick to the other port; it starts in port 2 |

The PC's mouse can be a Commodore 1351 mouse, for programs such as GEOS, or a pair of paddles. Press
Alt+M to switch, or start with `--mouse` or `--paddles`; some programs only look for a mouse when they
start. It is in the port that the joystick isn't in, so F10 swaps the two.

Click in the window to use it. The PC's cursor then disappears, until you press Alt+M again or switch to
another window with Alt+Tab. As paddles, moving left and right turns the first one, with the left button,
and moving up and down turns the second, with the right button.

## ROMs

The emulator reads `basic.bin` (8,192 bytes), `kernal.bin` (8,192 bytes) and `chargen.bin`
(4,096 bytes) from `roms`. If they aren't there, it uses the MEGA65 project's
[Open ROMs](https://github.com/MEGA65/open-roms) from `roms/open`. Those can't do calculations in
BASIC yet and are less compatible.

Disks also need the 1541 drive's ROM, `dos1541.bin` (16,384 bytes). There is no open-source
replacement for it here; without it the emulator runs with no drive.

The original ROMs are copyrighted and not included. Use `--roms FOLDER` for another folder.

## Testing

This also needs Git. The scripts are for Windows PowerShell.

```
powershell -ExecutionPolicy Bypass -File scripts/fetch-open-roms.ps1
powershell -ExecutionPolicy Bypass -File scripts/fetch-test-data.ps1
cargo test --workspace
```

The scripts are only needed once, and the test suites take about 1.3 GB unpacked. Tests fail
without those files, except the ones that need the original ROMs, which are skipped. Those include
all the VICE programs. A full run takes 15 to 25 minutes.

The tests use:

- [SingleStepTests](https://github.com/SingleStepTests/65x02): every CPU bus access, for all
  256 opcodes
- [Klaus Dormann's 6502 functional test](https://github.com/Klaus2m5/6502_65C02_functional_tests)
- Wolfgang Lorenz's C64 Emulator Test Suite, from the
  [VICE](https://vice-emu.sourceforge.io) project
- 797 programs from VICE's test bench: 288 for the VIC-II, 165 for the SID, 160 for the CIA, 73
  for the CPU, 46 for the disk drive, 39 for interrupts and 26 for cartridges. The ones that don't
  pass yet are listed in the `-failing.txt` files in `crates/c64-core/tests`.

## Headless runner

Boot, type a command, and save the picture (the calculation needs the original ROMs):

```
cargo run -p c64-headless -- c64 --frames 200 --type 'print 6*7\n' --frames 20 --text --screenshot screen.png
```

Start a program and press the fire button:

```
cargo run -p c64-headless -- c64 --load game.prg --frames 300 --joystick F --frames 10 --joystick - --frames 100 --screenshot game.png
```

Record 30 seconds of sound:

```
cargo run --release -p c64-headless -- c64 --load game.prg --frames 300 --wav music.wav --frames 1500
```

Run a program on a bare CPU with 64 KiB of RAM:

```
cargo run -p c64-headless -- --load program.bin@1000 --pc 1000 --until-trap --trace
```

Addresses are hexadecimal. Run it with an unknown option, such as `--help`, to list them all.

## Licence and credits

Copyright (C) 2026 Kai Jylkkä. Free to use, change and share under the
[GNU General Public License](LICENSE), version 3 or (at your option) any later version. If you distribute
a changed version, you must share its source code under the same licence. There is no warranty.

The sound emulation builds on [reSID](http://www.zimmers.net/anonftp/pub/cbm/crossplatform/emulators/resid/)
by Dag Lem, which is under the GNU General Public License, version 2 or later: the 6581's filter cutoff
table is from reSID, and the filter and envelopes follow its published analysis. Some details of the NTSC
video timing come from [VICE](https://vice-emu.sourceforge.io), also under that licence.
