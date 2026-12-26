use super::*;

struct Setup {
    vic: Vic,
    ram: Box<[u8; 0x10000]>,
    character: Box<[u8; 0x1000]>,
    color_ram: Box<[u8; 0x400]>,
}

impl Setup {
    /// Text screen at $0400 filled with character 1, whose rows are $80 to $87.
    fn new(control1: u8, control2: u8) -> Self {
        Self::with(VicModel::Mos6569, control1, control2)
    }

    fn with(model: VicModel, control1: u8, control2: u8) -> Self {
        let mut vic = Vic::new(model);
        vic.write(0x11, control1);
        vic.write(0x16, control2);
        vic.write(0x18, 0x14);
        vic.write(0x20, 14);
        vic.write(0x21, 6);
        let mut ram = Box::new([0; 0x10000]);
        ram[0x0400..0x07E8].fill(1);
        let mut character = Box::new([0; 0x1000]);
        for row in 0..8 {
            character[8 + row] = 0x80 | row as u8;
        }
        Setup {
            vic,
            ram,
            character,
            color_ram: Box::new([1; 0x400]),
        }
    }

    fn tick(&mut self) {
        self.vic.tick(&VicBus {
            ram: &self.ram,
            character: &self.character,
            color_ram: &self.color_ram,
            bank: 0,
            ultimax: false,
            ultimax_rom: None,
            cpu_data: 0,
        });
    }

    fn frames(&mut self, count: u64) {
        let end = self.vic.frames() + count;
        while self.vic.frames() < end {
            self.tick();
        }
    }

    fn pixel(&self, x: usize, y: usize) -> u8 {
        self.vic.frame()[y * FRAME_WIDTH + x]
    }
}

/// Top left of the display in the frame: a 32 pixel border, and line 51.
const LEFT: usize = 32;
const TOP: usize = 35;

#[test]
fn frame_length() {
    for (model, expected) in [
        (VicModel::Mos6569, 63 * 312),
        (VicModel::Mos6567R8, 65 * 263),
        (VicModel::Mos6567R56A, 64 * 262),
    ] {
        let mut s = Setup::with(model, 0x1B, 0x08);
        s.frames(1);
        let mut cycles = 0;
        let end = s.vic.frames() + 1;
        while s.vic.frames() < end {
            s.tick();
            cycles += 1;
        }
        assert_eq!(cycles, expected, "{model:?}");
    }
}

/// Its last lines come after the raster counter has started over.
#[test]
fn ntsc_picture_is_complete() {
    let mut s = Setup::with(VicModel::Mos8562, 0x1B, 0x08);
    s.frames(2);
    assert_eq!(s.vic.frame().len(), FRAME_WIDTH * 247);
    for (y, color) in [(0, 14), (22, 14), (23, 1), (222, 1), (223, 14), (246, 14)] {
        assert_eq!(s.pixel(LEFT, y), color, "line {y}");
    }
}

/// The 65-cycle line is longer than the range of sprite coordinates.
#[test]
fn ntsc_lines_repeat_coordinates() {
    let timing = VicModel::Mos6567R8.timing();
    let x: Vec<u16> = (1..=65)
        .flat_map(|cycle| (0..8).map(move |pixel| timing.beam_x(cycle, pixel)))
        .collect();
    assert_eq!(x[16 * 8], 24);
    for coordinate in 0..0x200 {
        let count = x.iter().filter(|&&x| x == coordinate).count();
        let expected = if (0x180..0x184).contains(&coordinate) {
            3
        } else {
            1
        };
        assert_eq!(count, expected, "{coordinate:X}");
    }
}

#[test]
fn draws_text_inside_the_border() {
    let mut s = Setup::new(0x1B, 0x08);
    s.frames(2);
    for (x, y, color) in [
        (LEFT, TOP - 1, 14),
        (LEFT - 1, TOP, 14),
        (LEFT, TOP, 1),
        (LEFT + 1, TOP, 6),
        (LEFT + 7, TOP + 1, 1),
        (LEFT + 312, TOP + 199, 1),
        (LEFT + 319, TOP + 199, 1),
        (LEFT + 320, TOP + 199, 14),
        (LEFT, TOP + 200, 14),
    ] {
        assert_eq!(s.pixel(x, y), color, "at {x},{y}");
    }
}

#[test]
fn narrow_borders_cover_the_edges() {
    let mut s = Setup::new(0x13, 0x00);
    s.frames(2);
    assert_eq!(s.pixel(LEFT + 6, TOP + 4), 14);
    assert_eq!(s.pixel(LEFT + 8, TOP + 3), 14);
    assert_eq!(s.pixel(LEFT + 8, TOP + 4), 1);
    assert_eq!(s.pixel(LEFT + 304, TOP + 100), 1);
    assert_eq!(s.pixel(LEFT + 311, TOP + 100), 14);
    assert_eq!(s.pixel(LEFT + 8, TOP + 195), 1);
    assert_eq!(s.pixel(LEFT + 8, TOP + 196), 14);
}

#[test]
fn scrolls() {
    let mut s = Setup::new(0x1D, 0x0B);
    s.frames(2);
    assert_eq!(s.pixel(LEFT, TOP + 2), 6);
    assert_eq!(s.pixel(LEFT + 3, TOP + 2), 1);
    // Row 1 of the character has its last pixel set too.
    assert_eq!(s.pixel(LEFT + 10, TOP + 2), 6);
    assert_eq!(s.pixel(LEFT + 10, TOP + 3), 1);
}

#[test]
fn blanked_screen_is_all_border_without_badlines() {
    let mut s = Setup::new(0x0B, 0x08);
    s.frames(1);
    let end = s.vic.frames() + 1;
    while s.vic.frames() < end {
        s.tick();
        assert!(s.vic.bus_available());
    }
    assert!(s.vic.frame().iter().all(|&c| c == 14));
}

#[test]
fn badlines_take_the_bus_for_43_cycles() {
    let mut s = Setup::new(0x1B, 0x08);
    s.frames(1);
    let mut lines = Vec::new();
    let end = s.vic.frames() + 1;
    while s.vic.frames() < end {
        s.tick();
        if !s.vic.bus_available() {
            match lines.last_mut() {
                Some((line, _, count)) if *line == s.vic.raster => *count += 1,
                _ => lines.push((s.vic.raster, s.vic.cycle, 1)),
            }
        }
    }
    let expected: Vec<_> = (0..25).map(|n| (0x33 + n * 8, 12, 43)).collect();
    assert_eq!(lines, expected);
}

#[test]
fn raster_interrupt_timing() {
    for (line, cycle) in [(100u16, 1), (300, 1), (0, 2)] {
        let mut s = Setup::new(0x1B | (line >> 1) as u8 & 0x80, 0x08);
        s.vic.write(0x12, line as u8);
        s.vic.write(0x1A, 1);
        s.frames(1);
        s.vic.write(0x19, 0xFF);
        // Leave the line first, in case it is the current one.
        for _ in 0..70 {
            s.tick();
        }
        assert!(!s.vic.irq());
        while !s.vic.irq() {
            s.tick();
        }
        assert_eq!((s.vic.raster, s.vic.cycle), (line, cycle));
        assert_eq!(s.vic.read(0x19), 0xF1);
        s.vic.write(0x19, 1);
        assert!(!s.vic.irq());
    }
}
