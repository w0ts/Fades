use std::path::Path;

use fades_formats::bstem::StemFile;

use crate::{Error, Progress, Track, append_as_stereo};

const MAX_FRAME: usize = 5760;

pub fn decode(path: &Path, progress: &dyn Progress) -> Result<Vec<Track>, Error> {
    let bytes = std::fs::read(path).map_err(|source| Error::Open {
        path: path.to_owned(),
        source,
    })?;
    let file =
        StemFile::parse(&bytes).ok_or_else(|| Error::Unsupported("not a stem file".into()))?;
    let header = &file.header;
    let frames = usize::try_from(header.frames).map_err(|_| Error::Empty)?;
    // The length is only what the file says: one its packets cannot hold is
    // a damaged file, not memory to ask for.
    let longest = file.packets.iter().map(Vec::len).min().unwrap_or(0);
    if frames > longest.saturating_mul(MAX_FRAME) {
        return Err(Error::Unsupported("a damaged stem file".into()));
    }
    // The stems are independent: each one decodes on its own thread.
    std::thread::scope(|scope| {
        let workers: Vec<_> = file
            .packets
            .iter()
            .enumerate()
            .map(|(stem, packets)| {
                scope.spawn(move || {
                    progress.start(stem, header.rate, Some(header.frames));
                    decode_stem(header, frames, packets, &|stereo| {
                        progress.decoded(stem, stereo);
                    })
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    })
}

/// One stem; `decoded` hears the samples decoded so far (without the
/// encoder's lead-in).
fn decode_stem(
    header: &fades_formats::bstem::Header,
    frames: usize,
    packets: &[Vec<u8>],
    decoded: &dyn Fn(&[f32]),
) -> Result<Track, Error> {
    let opus = |e: opus::Error| Error::Unsupported(e.to_string());
    let skip = header.pre_skip as usize;
    let mut decoder = opus::Decoder::new(header.rate, opus::Channels::Stereo).map_err(opus)?;
    let mut stereo = Vec::with_capacity(2 * frames);
    let mut buffer = vec![0.0; 2 * MAX_FRAME];
    for packet in packets {
        let n = decoder
            .decode_float(packet, &mut buffer, false)
            .map_err(opus)?;
        append_as_stereo(&mut stereo, &buffer[..2 * n], 2);
        let start = (2 * skip).min(stereo.len());
        let end = (2 * (skip + frames)).min(stereo.len());
        if end > start {
            decoded(&stereo[start..end]);
        }
    }
    stereo.drain(..(2 * skip).min(stereo.len()));
    stereo.resize(2 * frames, 0.0);
    Ok(Track::from_stereo(header.rate, stereo))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_formats::bstem::{Header, VERSION};
    use fades_formats::stem::StemInfo;

    fn silent(path: &Path, stems: usize, frames: usize) {
        let mut encoder =
            opus::Encoder::new(48_000, opus::Channels::Stereo, opus::Application::Audio).unwrap();
        let skip = usize::try_from(encoder.get_lookahead().unwrap()).unwrap();
        let input = vec![0.0; 2 * 960];
        let packets: Vec<Vec<u8>> = (0..(frames + skip).div_ceil(960))
            .map(|_| encoder.encode_vec_float(&input, 4000).unwrap())
            .collect();
        let info = StemInfo {
            name: "Stem".into(),
            color: "#000000".into(),
        };
        let file = StemFile {
            header: Header {
                version: VERSION,
                rate: 48_000,
                frames: frames as u64,
                pre_skip: skip as u32,
                stems: vec![info; stems],
                separation: None,
            },
            packets: vec![packets; stems],
        };
        std::fs::write(path, file.to_bytes().unwrap()).unwrap();
    }

    #[test]
    fn a_length_the_packets_cannot_hold_is_refused() {
        let dir = std::env::temp_dir().join(format!("fades-bstem-l-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.fstem");
        silent(&path, 4, 10_000);
        let good = StemFile::parse(&std::fs::read(&path).unwrap()).unwrap();
        for frames in [1 << 40, u64::MAX / 2, u64::MAX] {
            let mut file = good.clone();
            file.header.frames = frames;
            std::fs::write(&path, file.to_bytes().unwrap()).unwrap();
            assert!(decode(&path, &crate::progress::Silent).is_err(), "{frames}");
        }
        let mut file = good;
        file.header.pre_skip = u32::MAX;
        std::fs::write(&path, file.to_bytes().unwrap()).unwrap();
        assert_eq!(
            decode(&path, &crate::progress::Silent).unwrap()[0].frames(),
            10_000
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    struct Lengths(std::sync::Mutex<[usize; 4]>);

    impl Progress for Lengths {
        fn start(&self, stem: usize, rate: u32, frames: Option<u64>) {
            assert_eq!((rate, frames), (48_000, Some(10_000)), "stem {stem}");
        }

        fn decoded(&self, stem: usize, stereo: &[f32]) {
            let mut lengths = self.0.lock().unwrap();
            assert!(stereo.len() > lengths[stem], "only grows");
            lengths[stem] = stereo.len();
        }
    }

    #[test]
    fn each_stem_reports_its_progress_up_to_the_stored_length() {
        let dir = std::env::temp_dir().join(format!("fades-bstem-p-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.fstem");
        silent(&path, 4, 10_000);
        let heard = Lengths(std::sync::Mutex::new([0; 4]));
        decode(&path, &heard).unwrap();
        assert_eq!(*heard.0.lock().unwrap(), [20_000; 4]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stems_decode_to_the_stored_length() {
        let dir = std::env::temp_dir().join(format!("fades-bstem-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The extension the app wrote under its earlier name: still read.
        let path = dir.join("a.bstem");
        silent(&path, 4, 10_000);
        let stems = decode(&path, &crate::Silent).unwrap();
        assert_eq!(stems.len(), 4);
        for s in &stems {
            assert_eq!(s.sample_rate(), 48_000);
            assert_eq!(s.frames(), 10_000);
        }
        std::fs::write(&path, b"BSPNSTEM").unwrap();
        assert!(matches!(
            decode(&path, &crate::Silent),
            Err(Error::Unsupported(_))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
