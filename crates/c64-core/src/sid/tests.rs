use super::*;

const RATE: usize = 48_000;
const CLOCK_HZ: u32 = 985_248;

fn run(sid: &mut Sid, cycles: u32) {
    for _ in 0..cycles {
        sid.tick();
    }
}

/// A chip playing one note at full volume, past its attack.
fn playing(control: u8, frequency: u16) -> Sid {
    playing_on(SidModel::Mos6581, control, frequency)
}

fn playing_on(model: SidModel, control: u8, frequency: u16) -> Sid {
    let mut sid = Sid::new(model, CLOCK_HZ);
    sid.set_sample_rate(RATE as f64);
    let [low, high] = frequency.to_le_bytes();
    for (register, value) in [
        (0, low),
        (1, high),
        (3, 0x08),
        (5, 0x00),
        (6, 0xF0),
        (0x18, 0x0F),
        (4, control),
    ] {
        sid.write(register, value);
    }
    run(&mut sid, 200_000);
    sid.take_samples();
    sid
}

fn record(sid: &mut Sid, seconds: u32) -> Vec<f32> {
    run(sid, CLOCK_HZ * seconds);
    sid.take_samples()
}

/// Strength of one frequency.
fn level(samples: &[f32], frequency: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, &sample) in samples.iter().enumerate() {
        let angle = std::f64::consts::TAU * frequency * i as f64 / RATE as f64;
        re += sample as f64 * angle.cos();
        im += sample as f64 * angle.sin();
    }
    2.0 * f64::hypot(re, im) / samples.len() as f64
}

/// The strongest frequency from 20 to 2000 Hz, in steps of a quarter.
fn pitch(samples: &[f32]) -> f64 {
    let best = |samples: &[f32], candidates: Vec<f64>| {
        candidates
            .into_iter()
            .max_by(|&a, &b| level(samples, a).total_cmp(&level(samples, b)))
            .unwrap()
    };
    let coarse = best(
        &samples[..4800],
        (2..200).map(|i| i as f64 * 10.0).collect(),
    );
    best(
        samples,
        (-40..=40).map(|i| coarse + i as f64 / 4.0).collect(),
    )
}

#[test]
fn makes_the_requested_number_of_samples() {
    let samples = record(&mut playing(0x11, 7493), 2);
    assert!(samples.len().abs_diff(2 * RATE) <= 1, "{}", samples.len());
}

/// 7493 is concert pitch A (440 Hz) on a PAL machine: 7493 * 985248 / 2^24 = 440.03.
#[test]
fn every_waveform_has_the_right_pitch() {
    for control in [0x11, 0x21, 0x41] {
        let samples = record(&mut playing(control, 7493), 1);
        let pitch = pitch(&samples);
        assert!((pitch - 440.0).abs() <= 0.5, "{control:02X}: {pitch} Hz");
        assert!(level(&samples, 440.03) > 0.05, "{control:02X} is too quiet");
        assert!(samples.iter().all(|s| s.abs() <= 1.0));
    }
}

#[test]
fn silent_after_release() {
    let mut sid = playing(0x21, 7493);
    sid.write(4, 0x20);
    run(&mut sid, 200_000);
    sid.take_samples();
    let samples = record(&mut sid, 1);
    assert!(samples.iter().all(|s| s.abs() < 0.001));
}

#[test]
fn low_pass_filter_removes_overtones() {
    let mut sid = playing(0x21, 7493);
    let overtone = |samples: &[f32]| level(samples, 4400.3) / level(samples, 440.03);
    let open = overtone(&record(&mut sid, 1));
    sid.write(0x16, 0x50);
    sid.write(0x17, 0x01);
    sid.write(0x18, 0x1F);
    run(&mut sid, 100_000);
    sid.take_samples();
    let filtered = overtone(&record(&mut sid, 1));
    assert!(filtered < open / 10.0, "{open} -> {filtered}");
}

/// Changing the volume makes sound without any voice, which programs use to play samples. The
/// 8580 is much quieter at it.
#[test]
fn volume_register_plays_samples() {
    let loudness = |model| {
        let mut sid = Sid::new(model, CLOCK_HZ);
        sid.set_sample_rate(RATE as f64);
        // The envelopes start at a random level, so let them fall first.
        run(&mut sid, 100_000);
        sid.take_samples();
        for i in 0..1000 {
            sid.write(0x18, if i % 2 == 0 { 0x0F } else { 0x00 });
            run(&mut sid, 985);
        }
        level(&sid.take_samples(), 500.1)
    };
    let (old, new) = (loudness(SidModel::Mos6581), loudness(SidModel::Mos8580));
    assert!(old > 0.05, "{old}");
    assert!((0.0..old / 10.0).contains(&new), "{old} {new}");
}

#[test]
fn both_models_are_about_as_loud() {
    let loudness = |model| level(&record(&mut playing_on(model, 0x21, 7493), 1), 440.03);
    let ratio = loudness(SidModel::Mos8580) / loudness(SidModel::Mos6581);
    assert!((0.7..1.4).contains(&ratio), "{ratio}");
}

/// The 8580's cutoff frequency follows the register in a straight line, 12.5 kHz at the most.
#[test]
fn cutoff_of_the_8580() {
    for (cutoff, hz) in [(0x10u8, 782.0), (0x20, 1564.0), (0x40, 3127.0)] {
        let frequency = (hz * (1 << 24) as f64 / CLOCK_HZ as f64) as u16;
        let gain = filter_gain_on(SidModel::Mos8580, cutoff, 0, 15, frequency);
        assert!((0.6..0.8).contains(&gain), "{cutoff:02X}: {gain}");
    }
}

/// Values that a real 6581 gives, from the recordings of the reSID test programs.
#[test]
fn combined_waveforms_match_a_real_chip() {
    for (control, position, expected) in [
        (0x30, 0x3BF, 0x01),
        (0x30, 0x3F0, 0x1C),
        (0x30, 0x7E0, 0x38),
        (0x30, 0x7FF, 0x3F),
        (0x30, 0x500, 0x00),
        (0x50, 0x1FF, 0x3F),
        (0x50, 0x57F, 0xAF),
        (0x50, 0x7FF, 0xFF),
        (0x50, 0x840, 0xF7),
        (0x50, 0xE00, 0x3F),
        (0x60, 0x3FF, 0x3F),
        (0x60, 0x6FF, 0x6F),
        (0x60, 0x7F9, 0x7F),
        (0x60, 0x700, 0x00),
        (0x70, 0x7FF, 0x7F),
        (0x70, 0x5FF, 0x00),
    ] {
        let mut sid = Sid::new(SidModel::Mos6581, CLOCK_HZ);
        // Clear the oscillator, then let it run to the position.
        sid.write(0x12, 0x08);
        run(&mut sid, 2);
        sid.write(0x0F, 0x10);
        sid.write(0x12, control);
        run(&mut sid, position);
        let value = sid.read(0x1B);
        assert_eq!(value, expected, "{control:02X} at {position:03X}");
    }
}

/// Fraction of a tone that comes through the low-pass filter.
fn filter_gain(cutoff: u8, resonance: u8, sustain: u8, frequency: u16) -> f64 {
    filter_gain_on(SidModel::Mos6581, cutoff, resonance, sustain, frequency)
}

fn filter_gain_on(model: SidModel, cutoff: u8, resonance: u8, sustain: u8, frequency: u16) -> f64 {
    let mut sid = playing_on(model, 0x11, frequency);
    let hz = frequency as f64 * CLOCK_HZ as f64 / (1 << 24) as f64;
    sid.write(6, sustain << 4);
    run(&mut sid, 500_000);
    sid.take_samples();
    let direct = level(&record(&mut sid, 1), hz);
    sid.write(0x16, cutoff);
    sid.write(0x17, resonance << 4 | 1);
    sid.write(0x18, 0x1F);
    run(&mut sid, 100_000);
    sid.take_samples();
    level(&record(&mut sid, 1), hz) / direct
}

#[test]
fn resonance_boosts_the_cutoff_frequency() {
    // About 1600 Hz, for a quiet voice.
    let gain = |resonance| filter_gain(0x60, resonance, 1, 27_250);
    let (flat, sharp) = (gain(0), gain(15));
    assert!((0.4..0.7).contains(&flat), "{flat}");
    assert!((3.0..6.0).contains(&sharp), "{sharp}");
}

#[test]
fn loud_voices_open_the_filter() {
    let gain = |sustain| filter_gain(0x58, 0, sustain, 27_250);
    let (quiet, loud) = (gain(1), gain(15));
    assert!(loud > quiet * 1.15, "{quiet} {loud}");
}

/// The filter feeds back into itself, so bad settings could make it run away.
#[test]
fn stays_in_range_with_any_settings() {
    for model in [SidModel::Mos6581, SidModel::Mos8580] {
        stays_in_range(model);
    }
}

fn stays_in_range(model: SidModel) {
    let mut sid = Sid::new(model, CLOCK_HZ);
    sid.set_sample_rate(RATE as f64);
    let mut random = 1u32;
    for _ in 0..20_000 {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        sid.write((random >> 24) as u8 % 25, (random >> 16) as u8);
        run(&mut sid, 200);
    }
    // The strongest resonance with everything at its loudest.
    for register in 0..25 {
        sid.write(register, 0xFF);
    }
    for control in [4, 11, 18] {
        sid.write(control, 0x21);
    }
    run(&mut sid, 500_000);
    let loudest = sid.take_samples().iter().fold(0.0, |max: f32, s| {
        assert!(s.is_finite());
        max.max(s.abs())
    });
    assert!(loudest < 3.0, "{loudest}");
}
