use std::borrow::Cow;
use std::f32::consts::TAU;
use std::path::PathBuf;

use fades_encode::{Error, RATE, STEMS, generated_stems, write, write_with};
use fades_formats::bstem;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fades-encode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn stems(rate: u32) -> Vec<Vec<f32>> {
    let frames = 2 * rate as usize;
    (0..STEMS)
        .map(|k| {
            let hz = 110.0 * (k + 1) as f32;
            (0..frames)
                .flat_map(|i| {
                    let x = 0.2 * (TAU * hz * i as f32 / rate as f32).sin();
                    [x, x]
                })
                .collect()
        })
        .collect()
}

fn made_by() -> bstem::Separation {
    bstem::Separation {
        version: 7,
        model: "0123abcd".into(),
    }
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    dot / (rms(a) * rms(b) * a.len() as f32)
}

#[test]
fn written_stems_read_back_in_line_with_the_source() {
    let path = scratch("sines.fstem");
    let sources = stems(RATE);
    let mut steps = Vec::new();
    write(
        &path,
        RATE,
        std::array::from_fn(|k| sources[k].as_slice()),
        &made_by(),
        &mut |f| steps.push(f),
    )
    .unwrap();
    assert_eq!(steps.last(), Some(&1.0));

    let header = bstem::header(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(header.stems, generated_stems());
    assert_eq!(header.separation, Some(made_by()), "what separated them");
    let decoded = fades_decode::decode_stems(&path).unwrap();
    assert_eq!(decoded.len(), STEMS);
    for (stem, source) in decoded.iter().zip(&sources) {
        assert_eq!(stem.sample_rate(), RATE);
        assert_eq!(stem.samples().len(), source.len());
        let c = correlation(stem.samples(), source);
        assert!(c > 0.95, "in line with the source: {c}");
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn other_rates_are_stored_at_48_khz_with_the_same_duration() {
    let path = scratch("cd.fstem");
    let sources = stems(44_100);
    write(
        &path,
        44_100,
        std::array::from_fn(|k| sources[k].as_slice()),
        &made_by(),
        &mut |_| {},
    )
    .unwrap();
    let decoded = fades_decode::decode_stems(&path).unwrap();
    let stem = &decoded[0];
    assert_eq!(stem.sample_rate(), RATE);
    assert!(
        (stem.duration_s() - 2.0).abs() < 1e-3,
        "{}",
        stem.duration_s()
    );
    assert!((rms(stem.samples()) / rms(&sources[0]) - 1.0).abs() < 0.1);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn stems_of_different_lengths_are_refused() {
    let a = [0.0; 8];
    let b = [0.0; 6];
    assert!(
        write(
            &scratch("bad.fstem"),
            RATE,
            [&a, &a, &a, &b],
            &made_by(),
            &mut |_| {}
        )
        .is_err()
    );
}

#[test]
fn stems_handed_over_one_at_a_time_give_the_same_file() {
    let sources = stems(RATE);
    let whole = scratch("whole.fstem");
    let single = scratch("single.fstem");
    write(
        &whole,
        RATE,
        std::array::from_fn(|k| sources[k].as_slice()),
        &made_by(),
        &mut |_| {},
    )
    .unwrap();
    let mut asked = Vec::new();
    write_with(&single, RATE, &made_by(), &mut |_| {}, |k| {
        asked.push(k);
        Ok(Cow::Owned(sources[k].clone()))
    })
    .unwrap();
    assert_eq!(asked, [0, 1, 2, 3], "in order, each once");
    assert_eq!(
        std::fs::read(&whole).unwrap(),
        std::fs::read(&single).unwrap()
    );
}

#[test]
fn a_stem_of_another_length_or_a_missing_one_ends_the_write() {
    let sources = stems(RATE);
    let path = scratch("bad.fstem");
    let short = write_with(&path, RATE, &made_by(), &mut |_| {}, |k| {
        let n = if k == 2 { 100 } else { sources[k].len() };
        Ok(Cow::Borrowed(&sources[k][..n]))
    });
    assert!(matches!(short, Err(Error::Lengths)));
    let missing = write_with(&path, RATE, &made_by(), &mut |_| {}, |k| {
        if k == 1 {
            Err(Error::Encode("the stems are not all there".into()))
        } else {
            Ok(Cow::Borrowed(sources[k].as_slice()))
        }
    });
    assert!(matches!(missing, Err(Error::Encode(_))));
}
