//! The Track Editor's work off the screen's thread: the track's novelty
//! curve (what the helpers snap to and the grid is fitted on), the refits
//! through the helpers, and the stem lanes read from the stem file.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use eframe::egui::Color32;
use fades_analysis::refit::{self, Mode};
use fades_engine::STEMS;
use fades_formats::tempo::TempoMap;

use crate::waveform::{FineOutline, Peaks};

/// The novelty curve of the track the editor holds, once worked out.
#[derive(Debug, Default)]
pub struct Novelty {
    /// The track it is (or is being) worked out for.
    for_track: Option<usize>,
    curve: Option<Arc<[f32]>>,
    coming: Option<mpsc::Receiver<Arc<[f32]>>>,
}

/// The decoded track's identity: the same `Arc` is the same track.
fn key(track: &Arc<fades_decode::Track>) -> usize {
    Arc::as_ptr(track) as usize
}

impl Novelty {
    /// Starts working the curve out for `track` unless it is the one held
    /// or coming; takes in a finished one.
    pub fn follow(&mut self, track: Option<&Arc<fades_decode::Track>>) {
        if let Some(rx) = &self.coming
            && let Ok(curve) = rx.try_recv()
        {
            self.curve = Some(curve);
            self.coming = None;
        }
        let wanted = track.map(key);
        if wanted == self.for_track {
            return;
        }
        self.for_track = wanted;
        self.curve = None;
        self.coming = track.map(|track| {
            let (tx, rx) = mpsc::channel();
            let track = Arc::clone(track);
            std::thread::spawn(move || {
                let mono = fades_analysis::signal::mono_at_analysis_rate(&track);
                let envelopes = fades_analysis::onset::envelopes(&mono);
                let curve: Arc<[f32]> = fades_analysis::tempo::novelty(&envelopes).into();
                drop(tx.send(curve));
            });
            rx
        });
    }

    pub fn curve(&self) -> Option<&[f32]> {
        self.curve.as_deref()
    }

    pub fn working(&self) -> bool {
        self.coming.is_some()
    }
}

/// A refit on its way: the map it started from and the one coming.
#[derive(Debug)]
pub struct Refit {
    pub from: TempoMap,
    coming: mpsc::Receiver<TempoMap>,
}

impl Refit {
    /// Fits `map` again through its helpers on `novelty`, in `mode`.
    pub fn start(novelty: Arc<[f32]>, map: TempoMap, mode: Mode) -> Self {
        let (tx, coming) = mpsc::channel();
        let from = map.clone();
        std::thread::spawn(move || {
            let helpers = map.helpers().to_vec();
            let fitted = refit::refit(&novelty, &map, &helpers, mode).with_helpers(helpers);
            drop(tx.send(fitted));
        });
        Self { from, coming }
    }

    /// Where the refit is.
    pub fn take(&self) -> Fitting {
        match self.coming.try_recv() {
            Ok(map) => Fitting::Done(map),
            Err(mpsc::TryRecvError::Empty) => Fitting::Working,
            Err(mpsc::TryRecvError::Disconnected) => Fitting::Lost,
        }
    }
}

/// Where a refit is.
#[derive(Debug)]
pub enum Fitting {
    Working,
    Done(TempoMap),
    /// Its thread stopped without a map.
    Lost,
}

impl Novelty {
    /// The curve shared with a refit.
    pub fn shared(&self) -> Option<Arc<[f32]>> {
        self.curve.clone()
    }
}

/// The four stems' waveforms, names and colours, for the stem lanes.
#[derive(Debug)]
pub struct Lanes {
    pub peaks: [Peaks; STEMS],
    /// Each stem's finer outline, for the lanes zoomed in past the bins.
    pub fine: [FineOutline; STEMS],
    pub names: [String; STEMS],
    pub colours: [Color32; STEMS],
}

/// The stem lanes of the track the editor holds, read from its stem file
/// (the editor's deck plays the track itself, without its stems).
#[derive(Debug, Default)]
pub struct StemLanes {
    /// The file they are (or are being) read from.
    for_file: Option<PathBuf>,
    lanes: Option<Lanes>,
    coming: Option<mpsc::Receiver<Lanes>>,
}

impl StemLanes {
    /// Starts reading the lanes of `file` unless they are the ones held or
    /// coming; takes in finished ones. A file that cannot be read gives no
    /// lanes (logged).
    pub fn follow(&mut self, file: Option<&Path>) {
        if let Some(rx) = &self.coming {
            match rx.try_recv() {
                Ok(lanes) => {
                    self.lanes = Some(lanes);
                    self.coming = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.coming = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if file == self.for_file.as_deref() {
            return;
        }
        self.for_file = file.map(Path::to_path_buf);
        self.lanes = None;
        self.coming = file.map(|file| {
            let (tx, rx) = mpsc::channel();
            let file = file.to_path_buf();
            std::thread::spawn(move || match read_lanes(&file) {
                Ok(lanes) => drop(tx.send(lanes)),
                Err(e) => log::warn!("stem lanes of {}: {e}", file.display()),
            });
            rx
        });
    }

    pub fn lanes(&self) -> Option<&Lanes> {
        self.lanes.as_ref()
    }

    pub fn working(&self) -> bool {
        self.coming.is_some()
    }
}

/// The lanes of the stem file `file`: each stem's outline, as the decks'
/// lanes draw it, a finer one for zooming in (`FineOutline`, about 4 MB a
/// stem for 6 minutes), and its name and colour. The audio is not kept.
fn read_lanes(file: &Path) -> Result<Lanes, String> {
    let info = crate::stems::head(file, 44_100)?.info;
    let stems = fades_decode::decode_stems(file).map_err(|e| e.to_string())?;
    let found = stems.len();
    // Each stem's audio goes once its two outlines are taken.
    let (peaks, fine): (Vec<Peaks>, Vec<FineOutline>) = stems
        .into_iter()
        .map(|stem| {
            let mut peaks = Peaks::silent(stem.frames(), stem.sample_rate());
            peaks.fill(0, stem.samples());
            (peaks, FineOutline::of(&stem))
        })
        .unzip();
    let wrong = || format!("{found} stems instead of {STEMS}");
    let peaks: [Peaks; STEMS] = peaks.try_into().map_err(|_| wrong())?;
    let fine: [FineOutline; STEMS] = fine.try_into().map_err(|_| wrong())?;
    Ok(Lanes {
        peaks,
        fine,
        names: std::array::from_fn(|stem| crate::deck_view::stem_name(&info, stem)),
        colours: std::array::from_fn(|stem| {
            let [r, g, b] = crate::deck_view::stem_colour(&info, stem);
            Color32::from_rgb(r, g, b)
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(seconds: u32) -> Arc<fades_decode::Track> {
        let rate = 44_100;
        let samples: Vec<f32> = (0..rate * seconds)
            .flat_map(|i| {
                // A click every half second.
                let v = if i % (rate / 2) < 200 { 0.8 } else { 0.0 };
                [v, v]
            })
            .collect();
        Arc::new(fades_decode::Track::from_stereo(rate, samples))
    }

    fn wait<T>(mut done: impl FnMut() -> Option<T>) -> T {
        for _ in 0..2_000 {
            if let Some(v) = done() {
                return v;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the work never finished");
    }

    #[test]
    fn the_curve_is_worked_out_once_per_track() {
        let a = track(6);
        let mut novelty = Novelty::default();
        novelty.follow(Some(&a));
        assert!(novelty.working());
        wait(|| {
            novelty.follow(Some(&a));
            novelty.curve().map(<[f32]>::len)
        });
        assert!(!novelty.working(), "nothing more for the same track");
        novelty.follow(None);
        assert!(novelty.curve().is_none(), "no track, no curve");
    }

    #[test]
    fn a_refit_keeps_the_helpers() {
        let a = track(8);
        let mut novelty = Novelty::default();
        let curve = wait(|| {
            novelty.follow(Some(&a));
            novelty.shared()
        });
        let map = TempoMap::constant(121.0, 0.0).unwrap().with_helpers(vec![
            fades_formats::tempo::Helper {
                time_s: 2.0,
                kind: fades_formats::tempo::HelperKind::Downbeat,
            },
        ]);
        let refit = Refit::start(curve, map.clone(), Mode::Steady);
        let fitted = wait(|| match refit.take() {
            Fitting::Done(map) => Some(map),
            Fitting::Working => None,
            Fitting::Lost => panic!("lost"),
        });
        assert_eq!(fitted.helpers(), map.helpers());
        assert_eq!(refit.from, map);
    }

    #[test]
    fn the_stem_lanes_are_read_once_per_file() {
        let dir = std::env::temp_dir().join(format!("fades-editor-lanes-{}", std::process::id()));
        let file = dir.join("track.fstem");
        crate::stems::write_stale(&file, 44_100);
        let mut lanes = StemLanes::default();
        lanes.follow(Some(&file));
        assert!(lanes.working() && lanes.lanes().is_none());
        let names = wait(|| {
            lanes.follow(Some(&file));
            lanes.lanes().map(|l| l.names.clone())
        });
        let generated = fades_encode::generated_stems();
        assert_eq!(names[0], generated[0].name, "the stems' own names");
        assert!(!lanes.working(), "nothing more for the same file");
        lanes.follow(Some(&dir.join("missing.fstem")));
        assert!(lanes.lanes().is_none(), "another file, other lanes");
        wait(|| {
            lanes.follow(Some(&dir.join("missing.fstem")));
            (!lanes.working()).then_some(())
        });
        assert!(lanes.lanes().is_none(), "a file that cannot be read: none");
        lanes.follow(None);
        assert!(lanes.lanes().is_none() && !lanes.working());
        std::fs::remove_dir_all(&dir).ok();
    }
}
