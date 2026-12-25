use super::*;

const RATE: usize = 48_000;

fn run(sid: &mut Sid, cycles: u32) {
    for _ in 0..cycles {
        sid.tick();
    }
}

/// A chip playing one note at full volume, past its attack.
fn playing(control: u8, frequency: u16) -> Sid {
    let mut sid = Sid::new();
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
    run(sid, crate::machine::CLOCK_HZ * seconds);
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
    assert!(filtered < open / 20.0, "{open} -> {filtered}");
}

/// Changing the volume makes sound without any voice, which programs use to play samples.
#[test]
fn volume_register_plays_samples() {
    let mut sid = Sid::new();
    sid.set_sample_rate(RATE as f64);
    // The envelopes start at a random level, so let them fall first.
    run(&mut sid, 100_000);
    sid.take_samples();
    for i in 0..1000 {
        sid.write(0x18, if i % 2 == 0 { 0x0F } else { 0x00 });
        run(&mut sid, 985);
    }
    let samples = sid.take_samples();
    assert!(level(&samples, 500.1) > 0.05);
}
