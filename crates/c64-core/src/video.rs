//! Facts about the picture that programs outside the core need.

/// Visible part of the PAL picture: the 320x200 display with its borders.
pub const FRAME_WIDTH: usize = 384;
pub const FRAME_HEIGHT: usize = 272;

/// The 16 colours as 0xRRGGBB, from Philip Timmermann's ("Pepto") measurements.
pub const PALETTE: [u32; 16] = [
    0x000000, 0xFFFFFF, 0x68372B, 0x70A4B2, 0x6F3D86, 0x588D43, 0x352879, 0xB8C76F, 0x6F4F25,
    0x433900, 0x9A6759, 0x444444, 0x6C6C6C, 0x9AD284, 0x6C5EB5, 0x959595,
];
