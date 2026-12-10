use super::*;

fn sine(rate: u32, seconds: f32) -> Vec<f32> {
    let n = (rate as f32 * seconds) as usize;
    (0..n)
        .flat_map(|i| {
            let t = i as f32 / rate as f32;
            [
                (t * 440.0 * std::f32::consts::TAU).sin() * 0.5,
                (t * 660.0 * std::f32::consts::TAU).sin() * 0.5,
            ]
        })
        .collect()
}

#[test]
fn rates_map_to_ones_mp3_has() {
    assert_eq!(file_rate(44_100), 44_100);
    assert_eq!(file_rate(48_000), 48_000);
    assert_eq!(file_rate(32_000), 32_000);
    assert_eq!(file_rate(88_200), 44_100);
    assert_eq!(file_rate(96_000), 48_000);
}

#[test]
fn both_bit_rates_decode_back_at_the_right_length_and_rate() {
    let dir = std::env::temp_dir().join(format!("fades-mp3-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (kbps, rate) in [(Kbps::K256, 44_100), (Kbps::K320, 48_000)] {
        let path = dir.join(format!("{}.mp3", kbps.value()));
        let mut w = Mp3Writer::create(&path, rate, kbps).unwrap();
        let samples = sine(rate, 2.0);
        // Feed it in the recorder's irregular pieces.
        for piece in samples.chunks(2 * 1000 + 6) {
            w.write(piece, 1.0).unwrap();
        }
        assert!(w.data_bytes() > 0);
        w.finish().unwrap();
        let bytes = std::fs::metadata(&path).unwrap().len();
        let kbit_s = bytes as f64 * 8.0 / 2.0 / 1000.0;
        assert!(
            (kbit_s - f64::from(kbps.value())).abs() < 12.0,
            "{kbps:?}: {kbit_s} kbit/s"
        );
        let track = fades_decode::decode_file(&path).unwrap();
        assert_eq!(track.sample_rate(), rate, "{kbps:?}");
        let seconds = track.frames() as f64 / f64::from(rate);
        assert!((seconds - 2.0).abs() < 0.05, "{kbps:?}: {seconds} s");
        assert_eq!(track.samples().len() as u64, track.frames() as u64 * 2);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
