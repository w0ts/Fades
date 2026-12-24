use std::path::{Path, PathBuf};
use std::sync::Arc;

use fades_control::{LoadMode, StemPart, Trigger};
use fades_engine::{
    CompressorSettings, StemControls, StemLimiterSettings, StemMaster, StemMasterSettings, Stems,
};
use fades_formats::stem::{StemInfo, StemMetadata};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DefaultLoad {
    #[default]
    Stems,
    Track,
}

impl DefaultLoad {
    pub const ALL: [Self; 2] = [Self::Stems, Self::Track];

    pub fn name(self) -> &'static str {
        match self {
            Self::Stems => "Load as Stem",
            Self::Track => "Load as Track",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadAs {
    Primary,
    Alternative,
    Track,
    Stems,
}

impl From<LoadMode> for LoadAs {
    fn from(mode: LoadMode) -> Self {
        match mode {
            LoadMode::Alternative => Self::Alternative,
            LoadMode::Track => Self::Track,
            LoadMode::Stems => Self::Stems,
        }
    }
}

pub fn apply(controls: &mut StemControls, part: StemPart, trigger: Trigger) -> bool {
    let level = |current: f32| crate::mixer_view::level(current, trigger);
    let flip = |on: &mut bool| match trigger {
        Trigger::Press => {
            *on = !*on;
            true
        }
        Trigger::Set(v) => {
            *on = v >= 0.5;
            true
        }
        Trigger::Release | Trigger::Delta(_) | Trigger::Reset => false,
    };
    match part {
        StemPart::Volume => level(controls.volume)
            .map(|v| controls.volume = v)
            .is_some(),
        // Whether the filter works follows the knob (`StemControls::
        // filter_active`): the older "switches on" knob is the plain one.
        StemPart::Filter | StemPart::FilterEngaged => level(controls.filter)
            .map(|v| controls.filter = v)
            .is_some(),
        // A button takes the send all the way out, and back in.
        StemPart::FxAmount if trigger == Trigger::Press => {
            controls.fx_send = if controls.fx_active() { 0.0 } else { 1.0 };
            true
        }
        StemPart::FxAmount => level(controls.fx_send)
            .map(|v| controls.fx_send = v)
            .is_some(),
        StemPart::Mute => flip(&mut controls.mute),
        // The older on / off buttons of the filter and the send: what they
        // switched now follows the knobs, so a mapping to them stays valid
        // and does nothing.
        StemPart::FilterOn | StemPart::FxOn => false,
    }
}

/// The stem slots (drums, bass, other, vocals) in the order they are
/// drawn, foundation first: left to right in a row, bottom to top in a
/// column (a column top-down walks it reversed). The drums sit on the left
/// and at the bottom, the vocals on the right and on top. Display only:
/// files, the engine and the controls keep the slot order.
pub fn display_order() -> [usize; fades_engine::STEMS] {
    std::array::from_fn(|slot| slot)
}

pub fn is_stem_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().ends_with(".stem.mp4"))
}

pub fn stems_to_play(
    path: &Path,
    associated: Option<&Path>,
    preference: DefaultLoad,
    how: LoadAs,
) -> Option<PathBuf> {
    let source = if is_stem_file(path) {
        path
    } else {
        associated?
    };
    wants_stems(preference, how).then(|| source.to_path_buf())
}

/// Whether a load asks for stems: the preferred way, the other one, or an
/// explicit "Load as Track" / "Load as Stem".
pub fn wants_stems(preference: DefaultLoad, how: LoadAs) -> bool {
    let primary = preference == DefaultLoad::Stems;
    match how {
        LoadAs::Primary => primary,
        LoadAs::Alternative => !primary,
        LoadAs::Track => false,
        LoadAs::Stems => true,
    }
}

/// Whether stems are kept as files (in a folder, or beside the track): not on
/// iOS, where they live in the cache only.
pub const KEEPS_FILES: bool = !cfg!(target_os = "ios");

#[derive(Debug, Clone, PartialEq)]
pub struct StemDirs {
    pub own: PathBuf,
    /// The folders new stems went to before: theirs are used, none are
    /// written there.
    pub earlier: Vec<PathBuf>,
    pub theirs: Option<PathBuf>,
    /// Save new stems next to their track instead of in `own`.
    pub beside_track: bool,
    /// The stem cache of realtime stems, looked in last.
    pub cache: Option<PathBuf>,
}

/// The stem file kept next to a track: `Song.mp3` -> `Song.fstem`.
pub fn beside(track: &Path) -> PathBuf {
    track.with_extension(fades_formats::bstem::EXTENSION)
}

/// Where [`beside`] put it under the app's earlier name: `Song.bstem`.
fn earlier_beside(track: &Path) -> PathBuf {
    track.with_extension(fades_formats::bstem::EARLIER_EXTENSION)
}

/// Both places of an own stem file in `base`: the current extension, then
/// the earlier one.
fn own_stem_files(base: &Path, hash: [u32; 4]) -> [PathBuf; 2] {
    use fades_library::storage::{earlier_own_stem_file, own_stem_file};
    [own_stem_file(base, hash), earlier_own_stem_file(base, hash)]
}

impl StemDirs {
    /// The app's own folder alone, before the settings are read.
    pub fn own_only() -> Self {
        Self {
            own: default_dir(),
            earlier: Vec::new(),
            theirs: None,
            beside_track: false,
            cache: None,
        }
    }

    fn own_folders(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.own).chain(&self.earlier)
    }

    /// Stems already made for a track, wherever they were saved: next to the
    /// track, then the own folder and those of before, then another application's folder, then
    /// the stem cache. Own stem files under the earlier extension are found
    /// too.
    pub fn find(&self, hash: [u32; 4], track: Option<&Path>) -> Option<PathBuf> {
        use fades_library::storage::stem_file;
        track
            .into_iter()
            .flat_map(|t| [beside(t), earlier_beside(t)])
            .chain(self.own_folders().flat_map(|dir| own_stem_files(dir, hash)))
            .chain(
                self.own_folders()
                    .chain(&self.theirs)
                    .map(|base| stem_file(base, hash)),
            )
            .chain(self.cache.iter().flat_map(|dir| own_stem_files(dir, hash)))
            .find(|p| p.is_file())
    }

    /// Where new stems go, in order of preference: next to the track when
    /// the setting asks for it, else (or when that folder cannot be written)
    /// the own folder.
    pub fn targets(&self, hash: [u32; 4], track: &Path) -> Vec<PathBuf> {
        let own = fades_library::storage::own_stem_file(&self.own, hash);
        if self.beside_track {
            vec![beside(track), own]
        } else {
            vec![own]
        }
    }

    /// Stems the app made (and may delete): anything in the own folder, or
    /// a file in the app's own stem format.
    pub fn is_own(&self, file: &Path) -> bool {
        self.own_folders().any(|dir| file.starts_with(dir))
            || fades_formats::bstem::is_own_stem_file(file)
    }
}

pub fn default_dir() -> PathBuf {
    crate::dirs::music().join("Stems")
}

pub fn mastering(meta: &StemMetadata) -> StemMasterSettings {
    let c = &meta.mastering_dsp.compressor;
    let l = &meta.mastering_dsp.limiter;
    StemMasterSettings {
        compressor: CompressorSettings {
            enabled: c.enabled,
            input_gain_db: c.input_gain,
            output_gain_db: c.output_gain,
            threshold_db: c.threshold,
            dry_wet: c.dry_wet,
            attack_s: c.attack,
            release_s: c.release,
            ratio: c.ratio,
            hp_cutoff: c.hp_cutoff,
        },
        limiter: StemLimiterSettings {
            enabled: l.enabled,
            threshold_db: l.threshold,
            ceiling_db: l.ceiling,
            release_s: l.release,
        },
    }
}

/// What a stem file says about its stems: how to master them and their
/// names and colours.
pub struct StemHead {
    pub master: Box<StemMaster>,
    /// What `master` was made from: a restart at another rate makes it again.
    pub settings: StemMasterSettings,
    pub info: Vec<StemInfo>,
}

impl std::fmt::Debug for StemHead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StemHead")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

pub fn head(path: &Path, output_rate: u32) -> Result<StemHead, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let (settings, info) = if fades_formats::bstem::is_own_stem_file(path) {
        let header = fades_formats::bstem::header(&bytes);
        (
            StemMasterSettings::default(),
            header.map_or_default(|h| h.stems),
        )
    } else {
        let meta = fades_formats::stem::metadata(&bytes);
        (
            meta.as_ref().map_or_default(mastering),
            meta.map_or_default(|m| m.stems),
        )
    };
    Ok(StemHead {
        master: Box::new(StemMaster::new(&settings, f64::from(output_rate))),
        settings,
        info,
    })
}

/// What separated the stems of the file at `path`: what an own stem file
/// records (the earliest separation when it records none); `None` for
/// another application's stem file, or a file that cannot be read.
pub fn separated_by(path: &Path) -> Option<fades_formats::bstem::Separation> {
    use fades_formats::bstem;
    bstem::is_own_stem_file(path)
        .then(|| bstem::read_header(path))
        .flatten()
        .map(|h| h.separated_by())
}

/// Whether the stems at `path` were made by an earlier separation (or
/// another model) than this build's, and should be separated again.
pub fn stale(path: &Path) -> bool {
    fades_formats::bstem::stale(separated_by(path).as_ref(), &fades_separate::separation())
}

/// Writes stems of `frames` silent frames at `path`, as a separation from
/// before separations were recorded wrote them (tests).
#[cfg(test)]
pub(crate) fn write_stale(path: &Path, frames: usize) {
    let silence = vec![0.0; 2 * frames];
    let mut file = fades_encode::encode(
        44_100,
        std::array::from_fn(|_| silence.as_slice()),
        &fades_formats::bstem::Separation::earliest(),
        &mut |_| {},
    )
    .expect("silent stems encode");
    file.header.separation = None;
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, file.to_bytes().expect("short packets")));
    written.expect("a test folder");
}

/// The four stems of `path`; `progress` hears each one along the way.
pub fn decode(path: &Path, progress: &dyn fades_decode::Progress) -> Result<Arc<Stems>, String> {
    let tracks = fades_decode::decode_stems_with(path, progress).map_err(|e| e.to_string())?;
    let stems: [fades_engine::Track; fades_engine::STEMS] = tracks
        .try_into()
        .map_err(|t: Vec<_>| format!("{} stems instead of 4", t.len()))?;
    Ok(Arc::new(Stems(stems)))
}

/// The longest label under a mixer stem knob.
const SHORT_NAME: usize = 4;

/// A stem's name short enough for the label under its knob in the mixer:
/// the usual names by their short forms, any other by its first letters.
pub fn short_name(name: &str) -> String {
    let short = match name.trim().to_lowercase().as_str() {
        "vocals" | "vocal" | "voice" => "VOX",
        "drums" | "drum" => "DRUM",
        "other" | "others" => "OTHR",
        "melody" => "MEL",
        "instruments" | "instrumental" => "INST",
        _ => {
            return name
                .trim()
                .chars()
                .take(SHORT_NAME)
                .collect::<String>()
                .to_uppercase();
        }
    };
    short.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drums_sit_at_the_bottom_and_on_the_left() {
        let names: Vec<String> = display_order()
            .iter()
            .map(|&slot| fades_encode::generated_stems()[slot].name.clone())
            .collect();
        assert_eq!(names, ["Drums", "Bass", "Other", "Vocals"], "left to right");
        let short: Vec<String> = names.iter().map(|n| short_name(n)).collect();
        assert_eq!(short, ["DRUM", "BASS", "OTHR", "VOX"]);
        assert_eq!(
            short_name("Keyboards"),
            "KEYB",
            "any other name: its first letters"
        );
        let top_down: Vec<&str> = names.iter().rev().map(String::as_str).collect();
        assert_eq!(
            top_down,
            ["Vocals", "Other", "Bass", "Drums"],
            "top to bottom"
        );
    }

    #[test]
    fn load_as_track_asks_for_no_stems() {
        assert!(!wants_stems(DefaultLoad::Stems, LoadAs::Track));
        assert!(
            !wants_stems(DefaultLoad::Track, LoadAs::Primary),
            "tracks by default"
        );
        assert!(wants_stems(DefaultLoad::Stems, LoadAs::Primary));
        assert!(wants_stems(DefaultLoad::Track, LoadAs::Stems));
    }

    #[test]
    fn the_preference_and_the_action_pick_stems_or_track() {
        let stem = Path::new("/m/Artist - Title.STEM.mp4");
        let plain = Path::new("/m/Artist - Title.mp4");
        let plays = |path, pref, how| stems_to_play(path, None, pref, how).is_some();
        assert!(plays(stem, DefaultLoad::Stems, LoadAs::Primary));
        assert!(!plays(stem, DefaultLoad::Stems, LoadAs::Alternative));
        assert!(!plays(stem, DefaultLoad::Track, LoadAs::Primary));
        assert!(plays(stem, DefaultLoad::Track, LoadAs::Alternative));
        assert!(plays(stem, DefaultLoad::Track, LoadAs::Stems));
        assert!(!plays(stem, DefaultLoad::Stems, LoadAs::Track));
        assert!(
            !plays(plain, DefaultLoad::Stems, LoadAs::Stems),
            "not a stem file"
        );
        let generated = Path::new("/stems/001/ABC.stem.mp4");
        assert_eq!(
            stems_to_play(plain, Some(generated), DefaultLoad::Stems, LoadAs::Primary),
            Some(generated.to_path_buf())
        );
        assert_eq!(
            stems_to_play(plain, Some(generated), DefaultLoad::Stems, LoadAs::Track),
            None
        );
    }

    #[test]
    fn generated_stems_are_found_in_the_own_folder_first() {
        let root = std::env::temp_dir().join(format!("fades-stemdirs-{}", std::process::id()));
        let dirs = StemDirs {
            own: root.join("own"),
            earlier: Vec::new(),
            theirs: Some(root.join("theirs")),
            beside_track: false,
            cache: None,
        };
        let hash = [1, 2, 3, 4];
        assert_eq!(dirs.find(hash, None), None);
        let theirs = fades_library::storage::stem_file(&root.join("theirs"), hash);
        std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        std::fs::write(&theirs, b"x").unwrap();
        assert_eq!(dirs.find(hash, None), Some(theirs.clone()));
        assert!(!dirs.is_own(&theirs));
        let older = fades_library::storage::stem_file(&root.join("own"), hash);
        std::fs::create_dir_all(older.parent().unwrap()).unwrap();
        std::fs::write(&older, b"x").unwrap();
        assert_eq!(
            dirs.find(hash, None),
            Some(older.clone()),
            "an older own file"
        );
        let track = root.join("music/Song.mp3");
        let targets = dirs.targets(hash, &track);
        assert_eq!(targets.len(), 1, "one target without the setting");
        let own = targets[0].clone();
        assert!(fades_formats::bstem::is_own_stem_file(&own));
        std::fs::write(&own, b"x").unwrap();
        assert_eq!(dirs.find(hash, Some(&track)), Some(own.clone()));
        assert!(dirs.is_own(&own));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn stems_left_in_a_folder_of_before_are_found_and_none_are_made_there() {
        let root = tempfile::tempdir().unwrap();
        let before = root.path().join("before");
        let dirs = StemDirs {
            own: root.path().join("own"),
            earlier: vec![before.clone()],
            theirs: None,
            beside_track: false,
            cache: None,
        };
        let hash = [1, 2, 3, 4];
        let left = fades_library::storage::own_stem_file(&before, hash);
        std::fs::create_dir_all(left.parent().unwrap()).unwrap();
        std::fs::write(&left, b"x").unwrap();
        assert_eq!(dirs.find(hash, None), Some(left.clone()));
        assert!(dirs.is_own(&left));
        let targets = dirs.targets(hash, Path::new("/music/Song.mp3"));
        assert!(targets.iter().all(|t| !t.starts_with(&before)));
    }

    #[test]
    fn stems_saved_under_the_earlier_extension_are_still_found() {
        let root = std::env::temp_dir().join(format!("fades-earlier-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dirs = StemDirs {
            own: root.join("own"),
            earlier: Vec::new(),
            theirs: None,
            beside_track: false,
            cache: Some(root.join("cache")),
        };
        let write = |path: &Path| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        };
        let (a, b, c) = ([1, 1, 1, 1], [2, 2, 2, 2], [3, 3, 3, 3]);
        let cached = fades_library::storage::earlier_own_stem_file(&root.join("cache"), a);
        write(&cached);
        assert_eq!(dirs.find(a, None), Some(cached.clone()));
        assert!(dirs.is_own(&cached));
        let own = fades_library::storage::earlier_own_stem_file(&dirs.own, b);
        write(&own);
        assert_eq!(dirs.find(b, None), Some(own));
        let track = root.join("music/Song.mp3");
        let next_to = root.join("music/Song.bstem");
        write(&next_to);
        assert_eq!(dirs.find(c, Some(&track)), Some(next_to.clone()));
        assert!(dirs.is_own(&next_to));
        assert!(
            dirs.targets(c, &track)
                .iter()
                .all(|t| t.extension().is_some_and(|e| e == "fstem")),
            "new stems take the current extension"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_stem_cache_is_looked_in_last() {
        let root = std::env::temp_dir().join(format!("fades-cache-find-{}", std::process::id()));
        let dirs = StemDirs {
            own: root.join("own"),
            earlier: Vec::new(),
            theirs: None,
            beside_track: false,
            cache: Some(root.join("cache")),
        };
        let hash = [9, 9, 9, 9];
        let cached = fades_library::storage::own_stem_file(&root.join("cache"), hash);
        assert_eq!(dirs.find(hash, None), None);
        std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
        std::fs::write(&cached, b"x").unwrap();
        assert_eq!(dirs.find(hash, None), Some(cached.clone()));
        assert!(dirs.is_own(&cached), "cached stems may be removed");
        let own = dirs.targets(hash, &root.join("song.mp3"))[0].clone();
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, b"x").unwrap();
        assert_eq!(dirs.find(hash, None), Some(own));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn stems_next_to_the_track_come_first_and_fall_back_to_the_own_folder() {
        let root = std::env::temp_dir().join(format!("fades-beside-{}", std::process::id()));
        let dirs = StemDirs {
            own: root.join("own"),
            earlier: Vec::new(),
            theirs: None,
            beside_track: true,
            cache: None,
        };
        let hash = [5, 6, 7, 8];
        let track = root.join("music/Artist - Song.v2.mp3");
        let next_to = root.join("music/Artist - Song.v2.fstem");
        assert_eq!(beside(&track), next_to);
        assert_eq!(
            dirs.targets(hash, &track),
            vec![
                next_to.clone(),
                fades_library::storage::own_stem_file(&dirs.own, hash)
            ]
        );
        std::fs::create_dir_all(next_to.parent().unwrap()).unwrap();
        std::fs::write(&next_to, b"x").unwrap();
        let without_setting = StemDirs {
            beside_track: false,
            ..dirs.clone()
        };
        assert_eq!(
            without_setting.find(hash, Some(&track)),
            Some(next_to.clone())
        );
        assert!(dirs.is_own(&next_to));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn only_own_stems_from_an_earlier_separation_are_stale() {
        use fades_formats::bstem::{Header, Separation, StemFile, VERSION};
        let root = std::env::temp_dir().join(format!("fades-stale-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let write = |name: &str, separation: Option<Separation>| {
            let path = root.join(name);
            let file = StemFile {
                header: Header {
                    version: VERSION,
                    rate: 48_000,
                    frames: 0,
                    pre_skip: 0,
                    stems: fades_encode::generated_stems(),
                    separation,
                },
                packets: vec![Vec::new(); 4],
            };
            std::fs::write(&path, file.to_bytes().unwrap()).unwrap();
            path
        };
        let current = write("current.fstem", Some(fades_separate::separation()));
        assert!(!stale(&current));
        assert_eq!(separated_by(&current), Some(fades_separate::separation()));
        let before = write("before.fstem", None);
        assert!(stale(&before), "made before versions: the earliest");
        assert_eq!(separated_by(&before), Some(Separation::earliest()));
        assert!(
            stale(&write("earlier-name.bstem", None)),
            "the earlier extension"
        );
        let other_model = Separation {
            model: "another".into(),
            ..fades_separate::separation()
        };
        assert!(stale(&write("other.fstem", Some(other_model))));
        let theirs = write("Theirs.stem.mp4", None);
        assert!(!stale(&theirs), "another application's file: never");
        assert_eq!(separated_by(&theirs), None);
        assert!(!stale(&root.join("missing.fstem")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn mapped_controls_change_one_stem_control() {
        let mut c = StemControls::default();
        assert!(apply(&mut c, StemPart::Volume, Trigger::Set(0.25)));
        assert!((c.volume - 0.25).abs() < f32::EPSILON);
        assert!(apply(&mut c, StemPart::Mute, Trigger::Press));
        assert!(c.mute);
        assert!(!apply(&mut c, StemPart::Mute, Trigger::Release));
        assert!(c.mute, "a release does not flip back");
        assert!(
            !apply(&mut c, StemPart::Filter, Trigger::Press),
            "a knob ignores presses"
        );
    }

    #[test]
    fn the_older_on_buttons_of_a_mapping_do_nothing() {
        let mut c = StemControls::default();
        let before = c;
        for part in [StemPart::FilterOn, StemPart::FxOn] {
            for trigger in [Trigger::Press, Trigger::Set(1.0), Trigger::Set(0.0)] {
                assert!(!apply(&mut c, part, trigger), "{part:?} {trigger:?}");
            }
        }
        assert_eq!(c, before);
    }

    #[test]
    fn the_filter_and_the_send_switch_with_their_knobs_from_a_controller() {
        let mut c = StemControls::default();
        assert!(
            !c.filter_active() && c.fx_active(),
            "at rest: only the send"
        );
        assert!(apply(&mut c, StemPart::Filter, Trigger::Set(0.8)));
        assert!(c.filter_active(), "turned away: on");
        assert!(apply(&mut c, StemPart::Filter, Trigger::Set(0.5)));
        assert!(!c.filter_active(), "back at the centre: off");
        assert!(apply(&mut c, StemPart::FilterEngaged, Trigger::Set(0.2)));
        assert!(c.filter_active() && (c.filter - 0.2).abs() < f32::EPSILON);
        assert!(apply(&mut c, StemPart::FxAmount, Trigger::Set(0.0)));
        assert!(!c.fx_active(), "send at 0: off");
        assert!(apply(&mut c, StemPart::FxAmount, Trigger::Set(0.1)));
        assert!(c.fx_active(), "send above 0: on");
        for (send, what) in [(0.0, "any send goes out"), (1.0, "and comes back full")] {
            assert!(apply(&mut c, StemPart::FxAmount, Trigger::Press));
            assert!((c.fx_send - send).abs() < f32::EPSILON, "{what}");
        }
        assert!(!apply(&mut c, StemPart::FxAmount, Trigger::Release));
    }

    #[test]
    fn mastering_takes_the_file_values() {
        let json = r#"{"version":1,"stems":[],"mastering_dsp":{"compressor":{"enabled":true,"ratio":4,"threshold":-10,"attack":0.01,"release":0.5,"input_gain":3,"output_gain":-1,"hp_cutoff":120,"dry_wet":70},"limiter":{"enabled":false,"threshold":-2,"ceiling":-0.5,"release":0.05}}}"#;
        let meta: StemMetadata = serde_json::from_str(json).unwrap();
        let s = mastering(&meta);
        assert!(s.compressor.enabled && !s.limiter.enabled);
        assert!((s.compressor.ratio - 4.0).abs() < 1e-6);
        assert!((s.compressor.dry_wet - 70.0).abs() < 1e-6);
        assert!((s.limiter.ceiling_db + 0.5).abs() < 1e-6);
    }

    #[test]
    fn loads_a_factory_stem_file() {
        let Some(dir) = fades_formats::env::var_os("FADES_STEM_FILES") else {
            return;
        };
        let dir = std::path::Path::new(&dir);
        let Some(file) = std::fs::read_dir(dir).ok().and_then(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .find(|p| is_stem_file(p))
        }) else {
            return;
        };
        assert_eq!(head(&file, 48_000).unwrap().info.len(), 4);
        let stems = decode(&file, &fades_decode::Silent).unwrap();
        assert!(stems.0.iter().all(|t| t.frames() > 0));
    }
}
