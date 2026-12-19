use std::f32::consts::TAU;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Ui, pos2};
use fades_decode::Track;

use serde::{Deserialize, Serialize};

use crate::theme::Theme;
use fades_engine::STEMS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "SavedMode")]
pub enum WaveMode {
    ThreeBand,
    #[default]
    Spectrum,
    /// One colour. No longer a choice of the menus (a saved choice reads as
    /// three bands); the stem lanes and the fine view draw in it.
    Mono,
    /// The four stems in their colours, where the track has stems; the
    /// three bands where it has none.
    Stems,
    /// The waveform's outline, its frequencies stacked inside each column:
    /// bass at the centre line, highs at the edges, as bright as they are
    /// loud.
    Spectrogram,
    /// Time across, frequency up (bass at the bottom), the colour the
    /// level: the whole height for the spectrum.
    FullSpectrogram,
}

/// A mode as saved, with the one that was taken out of the menus.
#[derive(Deserialize)]
enum SavedMode {
    ThreeBand,
    Spectrum,
    Mono,
    Stems,
    Spectrogram,
    FullSpectrogram,
}

impl From<SavedMode> for WaveMode {
    fn from(saved: SavedMode) -> Self {
        match saved {
            SavedMode::ThreeBand | SavedMode::Mono => Self::ThreeBand,
            SavedMode::Spectrum => Self::Spectrum,
            SavedMode::Stems => Self::Stems,
            SavedMode::Spectrogram => Self::Spectrogram,
            SavedMode::FullSpectrogram => Self::FullSpectrogram,
        }
    }
}

impl WaveMode {
    /// The modes a person can choose.
    pub const ALL: [Self; 5] = [
        Self::ThreeBand,
        Self::Spectrum,
        Self::Stems,
        Self::Spectrogram,
        Self::FullSpectrogram,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::ThreeBand => "3 bands",
            Self::Spectrum => "Spectrum",
            Self::Mono => "Mono",
            Self::Stems => "Stems",
            Self::Spectrogram => "Spectrogram",
            Self::FullSpectrogram => "Full spectrogram",
        }
    }

    /// One of the two modes drawn from the track's spectrogram.
    pub fn is_spectrogram(self) -> bool {
        matches!(self, Self::Spectrogram | Self::FullSpectrogram)
    }

    /// The mode drawn where no spectrogram is (the whole-track overviews,
    /// or before the track's is worked out): Spectrum for the two
    /// spectrogram modes, the mode itself for the others.
    #[must_use]
    pub fn without_spectrogram(self) -> Self {
        if self.is_spectrogram() {
            Self::Spectrum
        } else {
            self
        }
    }
}

fn style_id() -> egui::Id {
    egui::Id::unique("fades-wave-style")
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaveStyle {
    pub mode: WaveMode,
    pub colors: [Color32; 3],
    pub direct: bool,
}

impl WaveStyle {
    /// The style with [`WaveMode::without_spectrogram`]'s mode.
    #[must_use]
    pub fn without_spectrogram(self) -> Self {
        Self {
            mode: self.mode.without_spectrogram(),
            ..self
        }
    }

    pub fn get(ctx: &egui::Context) -> Self {
        ctx.data(|d| d.get_temp(style_id()))
            .unwrap_or_else(|| Self {
                mode: WaveMode::default(),
                colors: WavePalette::default().colors(&crate::theme::get(ctx), [[0; 3]; 3]),
                direct: false,
            })
    }

    pub fn set(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(style_id(), self));
    }

    /// The decks' track overviews' style: the decks' colours in the
    /// overviews' own mode ([`Self::set_overview_mode`]); without one set,
    /// the decks' mode as a whole track shows it.
    pub fn overview(ctx: &egui::Context) -> Self {
        let style = Self::get(ctx);
        let mode = ctx.data(|d| d.get_temp(overview_mode_id()));
        Self {
            mode: mode.unwrap_or_else(|| style.mode.without_spectrogram()),
            ..style
        }
    }

    /// Sets the mode of the decks' track overviews.
    pub fn set_overview_mode(ctx: &egui::Context, mode: WaveMode) {
        ctx.data_mut(|d| d.insert_temp(overview_mode_id(), mode));
    }
}

fn overview_mode_id() -> egui::Id {
    egui::Id::unique("fades-overview-mode")
}

/// A waveform's look of its own: its mode and its colours (the Track
/// Editor's, apart from the decks'). Read field by field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WaveLook {
    pub mode: WaveMode,
    pub palette: WavePalette,
}

impl WaveLook {
    /// The style it draws with; `custom`: the custom palette's colours.
    pub fn style(self, theme: &Theme, custom: [[u8; 3]; 3]) -> WaveStyle {
        WaveStyle {
            mode: self.mode,
            colors: self.palette.colors(theme, custom),
            direct: crate::density::is_direct(self.palette),
        }
    }
}

mod fine;
pub mod glow;
mod palette;
pub mod sections;
mod spans;
pub mod spectro;
pub use fine::{Fine, FineOutline};
pub use palette::{PaletteChoice, WavePalette, paint_swatch};
use spans::Spans;

const LOW_HZ: f32 = 200.0;
const HIGH_HZ: f32 = 2_500.0;

pub use fades_library::overview::COLUMNS as OVERVIEW_COLUMNS;
use fades_library::overview::{OLD_STRIDE as OLD_OVERVIEW_STRIDE, stride as overview_stride};

pub const FRAMES_PER_BIN: usize = 256;

type Outline = (Vec<(f32, f32)>, Vec<[f32; 3]>, Vec<[f32; 3]>);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Peaks {
    bins: Vec<(f32, f32)>,
    bands: Vec<[f32; 3]>,
    band_max: Vec<[f32; 3]>,
    bin_s: f64,
    /// What the single-colour look compares each column with.
    glow: glow::Reference,
    pub density: crate::density::Density,
}

impl Peaks {
    /// The outline, bands and density of `track`. The density, the
    /// slowest part, is worked out on a second thread.
    pub fn compute(track: &Track) -> Self {
        std::thread::scope(|scope| {
            let density = scope.spawn(|| crate::density::Density::compute(track));
            let (bins, bands, band_max) = Self::outline(track);
            let levels = bins.iter().map(|&(lo, hi)| hi.max(-lo));
            let glow = glow::Reference::of(levels.zip(bands.iter().copied()));
            Self {
                bins,
                bands,
                band_max,
                glow,
                bin_s: FRAMES_PER_BIN as f64 / f64::from(track.sample_rate()),
                density: density
                    .join()
                    .unwrap_or_else(|p| std::panic::resume_unwind(p)),
            }
        })
    }

    /// Per bin: the lowest and highest sample, the mean and the peak of the
    /// three bands.
    fn outline(track: &Track) -> Outline {
        let rate = track.sample_rate() as f32;
        let coeff = |hz: f32| 1.0 - (-TAU * hz / rate).exp();
        let (a_low, a_high) = (coeff(LOW_HZ), coeff(HIGH_HZ));
        let (mut low1, mut low2, mut high1, mut high2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut bins = Vec::new();
        let mut bands = Vec::new();
        let mut band_max = Vec::new();
        for chunk in track.samples().chunks(FRAMES_PER_BIN * 2) {
            let (mut lo, mut hi) = (0.0f32, 0.0f32);
            let mut energy = [0.0f32; 3];
            let mut peak = [0.0f32; 3];
            let frames = chunk.as_chunks::<2>().0;
            for &[l, r] in frames {
                let s = l.midpoint(r);
                lo = lo.min(s);
                hi = hi.max(s);
                low1 += a_low * (s - low1);
                low2 += a_low * (low1 - low2);
                high1 += a_high * (s - high1);
                high2 += a_high * (high1 - high2);
                let split = [low2.abs(), (high2 - low2).abs(), (s - high2).abs()];
                for b in 0..3 {
                    energy[b] += split[b];
                    peak[b] = peak[b].max(split[b]);
                }
            }
            let n = frames.len().max(1) as f32;
            bins.push((lo, hi));
            bands.push(energy.map(|e| e / n));
            band_max.push(peak);
        }
        (bins, bands, band_max)
    }

    /// Flat peaks for a track of `frames` frames whose audio comes later,
    /// part by part (`fill`). Only the outline (mono lanes) is kept.
    pub fn silent(frames: usize, rate: u32) -> Self {
        let bins = frames.div_ceil(FRAMES_PER_BIN);
        Self {
            bins: vec![(0.0, 0.0); bins],
            bands: vec![[0.0; 3]; bins],
            band_max: vec![[0.0; 3]; bins],
            bin_s: FRAMES_PER_BIN as f64 / f64::from(rate),
            glow: glow::Reference::default(),
            density: crate::density::Density::compute(&Track::from_stereo(rate, Vec::new())),
        }
    }

    /// The outline of `stereo`, which starts at frame `first` (a multiple of
    /// `FRAMES_PER_BIN`). The loudest level so far grows with it; the
    /// bands (and so the usual balance) stay unknown.
    pub fn fill(&mut self, first: usize, stereo: &[f32]) {
        let start = (first / FRAMES_PER_BIN).min(self.bins.len());
        for (bin, chunk) in self.bins[start..]
            .iter_mut()
            .zip(stereo.chunks(FRAMES_PER_BIN * 2))
        {
            *bin = chunk
                .as_chunks::<2>()
                .0
                .iter()
                .fold((0.0f32, 0.0f32), |(lo, hi), &[l, r]| {
                    let s = l.midpoint(r);
                    (lo.min(s), hi.max(s))
                });
            self.glow = self.glow.louder(bin.1.max(-bin.0));
        }
    }

    pub fn overview(&self, columns: usize) -> Vec<u8> {
        let duration = self.bins.len() as f64 * self.bin_s;
        if duration <= 0.0 {
            return Vec::new();
        }
        let level = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let step = duration / columns as f64;
        (0..columns)
            .flat_map(|c| {
                let (t0, t1) = (c as f64 * step, (c + 1) as f64 * step);
                let (lo, hi) = self.range(t0, t1);
                let [l, m, h] = self.band_peaks(t0, t1);
                let [ml, mm, mh] = self.density.mean_bands(t0, t1);
                [
                    level(hi.max(-lo)),
                    level(l),
                    level(m),
                    level(h),
                    level(ml),
                    level(mm),
                    level(mh),
                ]
            })
            .collect()
    }

    fn bin_range(&self, from_s: f64, to_s: f64) -> Option<std::ops::Range<usize>> {
        if self.bins.is_empty() || to_s <= 0.0 {
            return None;
        }
        let start = ((from_s.max(0.0) / self.bin_s) as usize).min(self.bins.len());
        let end = ((to_s / self.bin_s).ceil() as usize)
            .max(1)
            .clamp(start, self.bins.len());
        Some(start..end)
    }

    fn bands(&self, from_s: f64, to_s: f64) -> [f32; 3] {
        self.bin_range(from_s, to_s).map_or([0.0; 3], |r| {
            self.bands[r].iter().fold([0.0f32; 3], |acc, b| {
                [acc[0].max(b[0]), acc[1].max(b[1]), acc[2].max(b[2])]
            })
        })
    }

    pub fn band_peaks(&self, from_s: f64, to_s: f64) -> [f32; 3] {
        self.bin_range(from_s, to_s).map_or([0.0; 3], |r| {
            self.band_max[r].iter().fold([0.0f32; 3], |acc, b| {
                [acc[0].max(b[0]), acc[1].max(b[1]), acc[2].max(b[2])]
            })
        })
    }

    /// The highest level, either side of zero, between the two times.
    pub fn amplitude(&self, from_s: f64, to_s: f64) -> f32 {
        let (lo, hi) = self.range(from_s, to_s);
        hi.max(-lo)
    }

    fn range(&self, from_s: f64, to_s: f64) -> (f32, f32) {
        self.bin_range(from_s, to_s).map_or((0.0, 0.0), |r| {
            self.bins[r]
                .iter()
                .fold((0.0, 0.0), |(lo, hi), &(a, b)| (lo.min(a), hi.max(b)))
        })
    }
}

pub fn spectral_color(colors: [Color32; 3], [low, mid, high]: [f32; 3]) -> Color32 {
    let split = low + mid + 0.01;
    let weights = [low / split, mid / split, high * high];
    let mut rgb = [0.0f32; 3];
    for (w, c) in weights.iter().zip(colors) {
        for (channel, v) in rgb.iter_mut().zip([c.r(), c.g(), c.b()]) {
            *channel += w * f32::from(v);
        }
    }
    let [r, g, b] = rgb.map(|v| v.min(255.0) as u8);
    Color32::from_rgb(r, g, b)
}

/// `colour` at full brightness: the same hue, its strongest channel at the
/// top, so a mix of the band colours does not come out muddy.
pub(crate) fn vivid(colour: Color32) -> Color32 {
    let [r, g, b, _] = colour.to_array();
    let top = r.max(g).max(b);
    if top == 0 {
        return colour;
    }
    let scale = 255.0 / f32::from(top);
    let up = |v: u8| (f32::from(v) * scale).round().min(255.0) as u8;
    Color32::from_rgb(up(r), up(g), up(b))
}

pub const PLAYED_DIM: f32 = 0.45;
const BAND_SCALE: [f32; 3] = [1.0, 0.8, 0.6];

/// One part of a waveform's column, from `top` to `bottom` (-1..1, up from
/// the centre line): `centre` at the centre line, fading to `edge` at its
/// ends (the same colour for a solid part).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    pub top: f32,
    pub bottom: f32,
    pub centre: Color32,
    pub edge: Color32,
}

impl Layer {
    pub fn solid(top: f32, bottom: f32, colour: Color32) -> Self {
        Self {
            top,
            bottom,
            centre: colour,
            edge: colour,
        }
    }

    /// The same part from `top` to `bottom`.
    #[must_use]
    pub fn spanning(self, top: f32, bottom: f32) -> Self {
        Self {
            top,
            bottom,
            ..self
        }
    }

    /// Both colours dimmed by `factor`.
    #[must_use]
    pub fn dimmed(self, factor: f32) -> Self {
        Self {
            centre: self.centre.gamma_multiply(factor),
            edge: self.edge.gamma_multiply(factor),
            ..self
        }
    }
}

pub fn column(peaks: &Peaks, style: &WaveStyle, t0: f64, t1: f64) -> Vec<Layer> {
    let (lo, hi) = peaks.range(t0, t1);
    layers(
        style,
        (peaks.band_peaks(t0, t1), peaks.bands(t0, t1)),
        (lo, hi),
        peaks.glow,
    )
}

/// A column's layers in `style`; `reference`: the track's, for the
/// single-colour look ([`glow`]).
fn layers(
    style: &WaveStyle,
    ([low, mids, high], mean_bands): ([f32; 3], [f32; 3]),
    (lo, hi): (f32, f32),
    reference: glow::Reference,
) -> Vec<Layer> {
    match style.mode {
        WaveMode::ThreeBand | WaveMode::Stems => {
            let mut layers: [(f32, Color32); 3] = std::array::from_fn(|b| {
                let level = [low, mids, high][b];
                ((level * BAND_SCALE[b]).min(1.0), style.colors[b])
            });
            layers.sort_by(|a, b| b.0.total_cmp(&a.0));
            layers
                .into_iter()
                .filter(|(h, _)| *h > 0.002)
                .map(|(h, c)| Layer::solid(h, -h, c))
                .collect()
        }
        WaveMode::Mono => {
            if hi <= lo {
                return Vec::new();
            }
            let level = (hi.max(-lo), glow::balance(mean_bands));
            let (centre, edge) = glow::colours(style.colors[1], level, reference);
            vec![Layer {
                top: hi,
                bottom: lo,
                centre,
                edge,
            }]
        }
        WaveMode::Spectrum | WaveMode::Spectrogram | WaveMode::FullSpectrogram => {
            if hi <= lo {
                return Vec::new();
            }
            // Full-bright hue, a little dimmer where the track is quiet.
            let colour = vivid(spectral_color(style.colors, mean_bands));
            let c = colour.gamma_multiply((hi.max(-lo) * 1.5).clamp(0.65, 1.0));
            vec![Layer::solid(hi, lo, c)]
        }
    }
}

/// The lowest and highest sample (the middle of left and right) of `audio`
/// between the two times, as the bins keep them; `None` outside the track.
pub fn sample_range(audio: &Track, from_s: f64, to_s: f64) -> Option<(f32, f32)> {
    let rate = f64::from(audio.sample_rate());
    let frames = audio.frames();
    let start = ((from_s.max(0.0) * rate) as usize).min(frames);
    let end = ((to_s.max(0.0) * rate).ceil() as usize).clamp(start, frames);
    let stereo = audio.samples().get(2 * start..2 * end)?;
    (start < end).then(|| {
        stereo
            .as_chunks::<2>()
            .0
            .iter()
            .fold((0.0f32, 0.0f32), |(lo, hi), &[l, r]| {
                let s = l.midpoint(r);
                (lo.min(s), hi.max(s))
            })
    })
}

/// A column's `layers` drawn from the bins (whose outline is `coarse`),
/// made as fine as the samples' outline `fine`: the outline itself where
/// the style draws it, else the bands scaled to it.
fn refined(
    layers: Vec<Layer>,
    mode: WaveMode,
    coarse: (f32, f32),
    (lo, hi): (f32, f32),
) -> Vec<Layer> {
    match mode {
        WaveMode::Spectrum | WaveMode::Mono | WaveMode::Spectrogram | WaveMode::FullSpectrogram => {
            layers
                .into_iter()
                .filter(|_| hi > lo)
                .map(|layer| layer.spanning(hi, lo))
                .collect()
        }
        WaveMode::ThreeBand | WaveMode::Stems => {
            let coarse = coarse.1.max(-coarse.0);
            if coarse <= 0.0 {
                return layers;
            }
            let scale = (hi.max(-lo) / coarse).min(1.0);
            layers
                .into_iter()
                .map(|layer| layer.spanning(layer.top * scale, layer.bottom * scale))
                .collect()
        }
    }
}

/// A column as `column` draws it, finer where it is shorter than a bin:
/// its outline then comes from `fine` (the decoded audio itself, or a
/// finer outline of it).
fn fine_column<F: Fine + ?Sized>(
    (peaks, fine): (&Peaks, &F),
    style: &WaveStyle,
    t0: f64,
    t1: f64,
) -> Vec<Layer> {
    let layers = column(peaks, style, t0, t1);
    if t1 - t0 >= peaks.bin_s {
        return layers;
    }
    match fine.outline(t0, t1) {
        Some(fine) => refined(layers, style.mode, peaks.range(t0, t1), fine),
        None => layers,
    }
}

pub fn paint(
    painter: &egui::Painter,
    rect: Rect,
    peaks: &Peaks,
    window: (f64, f64),
    position_s: f64,
    style: &WaveStyle,
) {
    paint_columns(painter, rect, window, position_s, |t0, t1| {
        column(peaks, style, t0, t1)
    });
}

/// As [`paint`], from a finer source too (the decoded audio, or a
/// [`FineOutline`]) where a column is shorter than a bin: zoomed far in,
/// the waveform keeps the track's own detail instead of the bins' steps.
pub fn paint_fine<F: Fine + ?Sized>(
    painter: &egui::Painter,
    rect: Rect,
    sources: (&Peaks, &F),
    window: (f64, f64),
    position_s: f64,
    style: &WaveStyle,
) {
    paint_columns(painter, rect, window, position_s, |t0, t1| {
        fine_column(sources, style, t0, t1)
    });
}

/// Draws each column of `window` in `rect` as `layers` gives it, dimmed
/// where it is played.
fn paint_columns(
    painter: &egui::Painter,
    rect: Rect,
    (from_s, to_s): (f64, f64),
    position_s: f64,
    layers: impl Fn(f64, f64) -> Vec<Layer>,
) {
    let mid = rect.center().y;
    let half = rect.height() * 0.48;
    let ppp = painter.ctx().pixels_per_point();
    let mut spans = Spans::new(ppp);
    for (x, t0, t1) in columns(rect, (from_s, to_s), ppp) {
        for layer in layers(t0, t1) {
            let layer = if t0 < position_s {
                layer.dimmed(PLAYED_DIM)
            } else {
                layer
            };
            spans.layer(x, (mid, half), layer);
        }
    }
    spans.paint(painter);
}

/// The columns, one a point wide, that draw the seconds `window` in
/// `rect`: each as `(x, from_s, to_s)`. A column always covers the same
/// stretch of the track (whole multiples of a column's seconds, from the
/// track's start), moved to within half a screen pixel of where that
/// stretch starts: while the track scrolls, the columns move with it by
/// whole screen pixels and keep their shapes, instead of being cut afresh
/// at every frame.
pub(crate) fn columns(
    rect: Rect,
    (from_s, to_s): (f64, f64),
    pixels_per_point: f32,
) -> impl Iterator<Item = (f32, f64, f64)> {
    let step = (to_s - from_s) / f64::from(rect.width().max(1.0));
    let valid = step > 0.0 && step.is_finite() && from_s.is_finite();
    let at = if valid { from_s / step } else { 0.0 };
    let mut first = at.floor();
    let ppp = f64::from(pixels_per_point.max(0.5));
    // Points left of the rect the first column starts, in whole pixels.
    let mut shift = ((at - first) * ppp).round() / ppp;
    if shift >= 1.0 {
        first += 1.0;
        shift -= 1.0;
    }
    let (left, right) = (rect.left(), rect.right());
    let count = if valid {
        (f64::from(right - left) + shift).ceil().max(0.0) as usize
    } else {
        0
    };
    (0..count).filter_map(move |i| {
        let x = left - shift as f32 + i as f32;
        let t0 = (first + i as f64) * step;
        (x < right).then_some((x.max(left), t0, t0 + step))
    })
}

/// The stems of a track, for a waveform drawn in their colours.
pub struct StemWave<'a> {
    pub peaks: &'a [Peaks; STEMS],
    /// In the order they stack, from the centre line out.
    pub order: [usize; STEMS],
    pub colours: [Color32; STEMS],
}

/// Where each stem's band sits in a column as tall as the mix (`mix`,
/// 0..1 from the centre line), in proportion to the stem's level: each
/// band as `(from, to)`, stacked in `order`. `None` while the stems are
/// silent there (not separated yet), so the bands show instead.
pub fn stem_stack(
    mix: f32,
    levels: [f32; STEMS],
    order: [usize; STEMS],
) -> Option<[(f32, f32); STEMS]> {
    let sum: f32 = levels.iter().sum();
    if sum <= 1e-4 || mix <= 0.0 {
        return None;
    }
    let scale = mix.min(1.0) / sum;
    let mut bands = [(0.0, 0.0); STEMS];
    let mut at = 0.0;
    for stem in order {
        let to = at + levels[stem] * scale;
        bands[stem] = (at, to);
        at = to;
    }
    Some(bands)
}

/// A waveform as tall as the mix, split into the stems' colours; where the
/// stems are silent it draws `fallback` (the three bands).
pub fn paint_stems(
    painter: &egui::Painter,
    rect: Rect,
    (mix, stems): (&Peaks, &StemWave),
    (from_s, to_s): (f64, f64),
    position_s: f64,
    fallback: &WaveStyle,
) {
    let mid = rect.center().y;
    let half = rect.height() * 0.48;
    let ppp = painter.ctx().pixels_per_point();
    let mut spans = Spans::new(ppp);
    for (x, t0, t1) in columns(rect, (from_s, to_s), ppp) {
        let played = |c: Color32| {
            if t0 < position_s {
                c.gamma_multiply(PLAYED_DIM)
            } else {
                c
            }
        };
        let levels = std::array::from_fn(|s| stems.peaks[s].amplitude(t0, t1));
        if let Some(bands) = stem_stack(mix.amplitude(t0, t1), levels, stems.order) {
            for (stem, (from, to)) in bands.into_iter().enumerate() {
                if to - from < 0.002 {
                    continue;
                }
                let colour = played(stems.colours[stem]);
                spans.line(x, (mid - to * half, mid - from * half), colour);
                spans.line(x, (mid + from * half, mid + to * half), colour);
            }
        } else {
            for layer in column(mix, fallback, t0, t1) {
                let layer = if t0 < position_s {
                    layer.dimmed(PLAYED_DIM)
                } else {
                    layer
                };
                spans.layer(x, (mid, half), layer);
            }
        }
    }
    spans.paint(painter);
}

pub fn paint_overview(
    painter: &egui::Painter,
    rect: Rect,
    overview: &[u8],
    played: Option<f32>,
    style: &WaveStyle,
) {
    let columns = overview.len() / overview_stride(overview);
    if columns == 0 {
        return;
    }
    let mid = rect.center().y;
    let half = rect.height() * 0.48;
    let width = rect.width().max(1.0);
    let mut spans = Spans::new(painter.ctx().pixels_per_point());
    // Only the single-colour look compares its columns with the track's.
    let reference = if style.mode == WaveMode::Mono {
        overview_reference(overview, columns)
    } else {
        glow::Reference::default()
    };
    let mut x = rect.left();
    while x < rect.right() {
        let f = (x - rect.left()) / width;
        let c = ((f * columns as f32) as usize).min(columns - 1);
        for layer in overview_column(overview, c, style, reference) {
            let layer = if played.is_some_and(|p| f < p) {
                layer.dimmed(PLAYED_DIM)
            } else {
                layer
            };
            spans.layer(x, (mid, half), layer);
        }
        x += 1.0;
    }
    spans.paint(painter);
}

/// An overview's column `c`: its level, band peaks and band means (the
/// peaks again in an overview of the earlier kind, which kept no means).
fn overview_facts(overview: &[u8], c: usize) -> (f32, [f32; 3], [f32; 3]) {
    let stride = overview_stride(overview);
    let at = |i: usize| f32::from(overview[stride * c + i]) / 255.0;
    let peaks = [at(1), at(2), at(3)];
    let means = if stride == OLD_OVERVIEW_STRIDE {
        peaks
    } else {
        [at(4), at(5), at(6)]
    };
    (at(0), peaks, means)
}

/// The track's loudest level and usual balance, from its overview's
/// `columns` columns.
fn overview_reference(overview: &[u8], columns: usize) -> glow::Reference {
    glow::Reference::of((0..columns).map(|c| {
        let (amp, _, means) = overview_facts(overview, c);
        (amp, means)
    }))
}

fn overview_column(
    overview: &[u8],
    c: usize,
    style: &WaveStyle,
    reference: glow::Reference,
) -> Vec<Layer> {
    let (amp, peaks, means) = overview_facts(overview, c);
    let old = overview_stride(overview) == OLD_OVERVIEW_STRIDE;
    if old || style.mode.without_spectrogram() != WaveMode::Spectrum {
        return layers(style, (peaks, means), (-amp, amp), reference);
    }
    if amp <= 0.0 {
        return Vec::new();
    }
    let colour = crate::density::band_colour(means, style.colors, style.direct);
    vec![Layer::solid(amp, -amp, colour)]
}

/// The density picture of `window` in `rect`, a screen pixel per column.
/// Its columns sit on the track's own grid of pixel-wide stretches (as
/// [`columns`] and the spectrogram views' do), so a track that scrolls
/// moves them by whole pixels and they keep their shapes, instead of every
/// frame cutting them afresh at the window's sub-pixel start.
pub fn density_image(
    ui: &Ui,
    rect: Rect,
    peaks: &Peaks,
    window: (f64, f64),
    style: &WaveStyle,
) -> egui::ColorImage {
    let Some(pixels) = spectro::Pixels::of(rect, window, ui.ctx().pixels_per_point()) else {
        return peaks.density.image(window, 1, style.colors, style.direct);
    };
    peaks.density.image_on_grid(
        (pixels.first, pixels.step),
        pixels.count,
        style.colors,
        style.direct,
    )
}

/// Puts `image` into `texture`: into the same texture when it is the same
/// size, so the graphics processor makes no new one (a view that scrolls
/// gives a new picture every frame), else as a new texture.
pub fn refill(texture: &mut egui::TextureHandle, image: egui::ColorImage) {
    if texture.size() == image.size {
        texture.set_partial([0, 0], image, egui::TextureOptions::LINEAR);
    } else {
        texture.set(image, egui::TextureOptions::LINEAR);
    }
}

pub fn paint_texture(painter: &egui::Painter, rect: Rect, texture: &egui::TextureHandle) {
    painter.image(
        texture.id(),
        rect,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
}

pub fn dim_played(painter: &egui::Painter, rect: Rect, window: (f64, f64), position_s: f64) {
    let x = x_of(rect, window, position_s).clamp(rect.left(), rect.right());
    if x > rect.left() {
        painter.rect_filled(
            Rect::from_min_max(rect.min, egui::pos2(x, rect.bottom())),
            0.0,
            egui::Color32::from_black_alpha(115),
        );
    }
}

pub fn x_of(rect: Rect, (from_s, to_s): (f64, f64), t_s: f64) -> f32 {
    rect.left() + ((t_s - from_s) / (to_s - from_s)) as f32 * rect.width()
}

pub fn time_at(rect: Rect, (from_s, to_s): (f64, f64), pos: Pos2) -> f64 {
    let frac = f64::from((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
    from_s + frac * (to_s - from_s)
}

/// Seconds the track moves when the waveform is dragged `dx` pixels: the
/// audio follows the pointer, so dragging right goes back in the track.
pub fn drag_seconds(rect: Rect, (from_s, to_s): (f64, f64), dx: f32) -> f64 {
    -f64::from(dx / rect.width().max(1.0)) * (to_s - from_s)
}

pub fn marker(painter: &egui::Painter, rect: Rect, x: f32, color: Color32, width: f32) {
    if x >= rect.left() && x <= rect.right() {
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(width, color),
        );
    }
}

/// The tint over a loop that plays, and over one only set (alpha of the
/// loop colour, laid over the waveform so it still shows through).
const LOOP_TINT_ON: u8 = 72;
const LOOP_TINT_SET: u8 = 30;
/// The width of a loop's ends when it plays, and when it is only set.
const LOOP_EDGE_ON: f32 = 2.0;
const LOOP_EDGE_SET: f32 = 1.0;
/// How much a set loop's ends fade from the loop colour.
const LOOP_EDGE_SET_FADE: f32 = 0.6;
/// How far the ticks of a loop's ends run in at the top and the bottom.
const LOOP_BRACKET: f32 = 6.0;

/// How a loop shows on a waveform: the tint over it and its ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopLook {
    pub fill: Color32,
    pub edge: Stroke,
}

/// A loop that plays shows brighter than one only set.
pub fn loop_look(active: bool) -> LoopLook {
    let (alpha, width, edge) = if active {
        (LOOP_TINT_ON, LOOP_EDGE_ON, LOOP_IN)
    } else {
        (
            LOOP_TINT_SET,
            LOOP_EDGE_SET,
            LOOP_IN.gamma_multiply(LOOP_EDGE_SET_FADE),
        )
    };
    LoopLook {
        fill: Color32::from_rgba_unmultiplied(LOOP_IN.r(), LOOP_IN.g(), LOOP_IN.b(), alpha),
        edge: Stroke::new(width, edge),
    }
}

/// The loop over the waveform (paint it after the waveform): a tint over
/// the seconds it covers and a bracket at each end that shows.
pub fn loop_region(
    painter: &egui::Painter,
    rect: Rect,
    window: (f64, f64),
    (start_s, end_s): (f64, f64),
    active: bool,
) {
    let Some(span) = loop_span(rect, window, (start_s, end_s)) else {
        return;
    };
    let look = loop_look(active);
    painter.rect_filled(span, 0.0, look.fill);
    let half = look.edge.width / 2.0;
    let tick = LOOP_BRACKET.min(span.width() / 2.0);
    for (at, inward) in [(start_s, 1.0), (end_s, -1.0)] {
        let x = x_of(rect, window, at);
        if x < rect.left() || x > rect.right() {
            continue;
        }
        // Inside the loop, so an end at the edge of the view still shows.
        let x = x + inward * half;
        let tip = x + inward * tick;
        let (top, bottom) = (rect.top() + half, rect.bottom() - half);
        painter.add(egui::Shape::line(
            vec![
                pos2(tip, top),
                pos2(x, top),
                pos2(x, bottom),
                pos2(tip, bottom),
            ],
            look.edge,
        ));
    }
}

const LOOP_IN: Color32 = crate::toolkit::LOOP;

/// How much of the mix colour the tint over a transition's span takes.
const MIX_TINT: f32 = 0.22;
/// The width of the span's ends, of the bass swap's line, and of the mark
/// where a track comes in.
const MIX_EDGE: f32 = 1.0;
const MIX_SWAP: f32 = 2.0;
const MIX_IN_LINE: f32 = 4.0;
/// The tallest the flag of that mark gets.
const MIX_IN_FLAG: f32 = 10.0;

/// A transition over the waveform: a tint from its start to its end, a
/// line at each and a stronger one at the bass swap.
pub fn mix_span(
    painter: &egui::Painter,
    rect: Rect,
    window: (f64, f64),
    (start_s, swap_s, end_s): (f64, f64, f64),
    colour: Color32,
) {
    let Some(span) = loop_span(rect, window, (start_s, end_s)) else {
        return;
    };
    painter.rect_filled(span, 0.0, colour.gamma_multiply(MIX_TINT));
    for (at, width) in [(start_s, MIX_EDGE), (end_s, MIX_EDGE), (swap_s, MIX_SWAP)] {
        marker(painter, rect, x_of(rect, window, at), colour, width);
    }
}

/// Where a waiting track comes in: a line wider than the playhead drawn
/// over it, with a flag half way up, clear of the cues' tags and marks.
pub fn mix_in(painter: &egui::Painter, rect: Rect, window: (f64, f64), at_s: f64, colour: Color32) {
    let x = x_of(rect, window, at_s);
    if x < rect.left() || x > rect.right() {
        return;
    }
    marker(painter, rect, x, colour, MIX_IN_LINE);
    let flag = MIX_IN_FLAG.min(rect.height() / 2.0);
    let mid = rect.center().y;
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(x, mid - flag),
            pos2(x + flag, mid),
            pos2(x, mid + flag),
        ],
        colour,
        Stroke::NONE,
    ));
}

/// Where IN marked a loop that still waits for its OUT.
pub fn pending_loop_in(start_s: Option<f64>, end_s: Option<f64>) -> Option<f64> {
    start_s.filter(|_| end_s.is_none())
}

/// The start IN marked, flagged until OUT closes the loop.
pub fn loop_in(painter: &egui::Painter, rect: Rect, window: (f64, f64), t_s: f64) {
    let x = x_of(rect, window, t_s);
    if x < rect.left() || x > rect.right() {
        return;
    }
    marker(painter, rect, x, LOOP_IN, 2.0);
    let tag = Rect::from_min_size(pos2(x, rect.bottom() - 11.0), egui::vec2(17.0, 11.0));
    painter.rect_filled(tag, 0.0, LOOP_IN);
    painter.text(
        tag.center(),
        egui::Align2::CENTER_CENTER,
        "IN",
        egui::FontId::monospace(9.0),
        Color32::BLACK,
    );
}

pub fn loop_span(rect: Rect, window: (f64, f64), (start_s, end_s): (f64, f64)) -> Option<Rect> {
    let x0 = x_of(rect, window, start_s).max(rect.left());
    let x1 = x_of(rect, window, end_s).min(rect.right());
    (x1 > x0).then(|| Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom())))
}

/// The side of a waveform its marks go along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Top,
    Foot,
}

/// The tag of a hotcue at the end of its line; a memory cue's is smaller
/// and carries no number.
pub const TAG: f32 = 15.0;
/// A hotcue's tag on a low waveform (a table row's), which it must not hide.
const LOW_TAG: f32 = 11.0;
/// How much of a waveform's height a hotcue's tag takes at most.
const TAG_SHARE: f32 = 0.4;
/// The size of a tag's number for each point of the tag: in a plain tag, and
/// in a shape, which leaves less room.
const NUMBER: (f32, f32) = (0.85, 0.7);
const MEMORY_TAG: f32 = 7.0;
/// How tall a loop cue's band runs along the top.
const LOOP_BAND: f32 = 3.0;
/// The space between a tag and the cue's name after it.
pub const NAME_GAP: f32 = 3.0;

/// A cue point as its mark draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CueAt {
    pub start_s: f64,
    /// A loop's length; 0 for the other types.
    pub len_s: f64,
    pub kind: fades_engine::CueKind,
    /// The hotcue pad (from 0); `None` for a memory cue.
    pub pad: Option<usize>,
    /// Where on its line the tag goes.
    pub edge: Edge,
}

/// Where the tag of a cue whose line is at `x` is drawn, and clicked.
pub fn tag_rect(rect: Rect, x: f32, pad: bool, edge: Edge) -> Rect {
    let size = if pad {
        (rect.height() * TAG_SHARE).clamp(LOW_TAG, TAG)
    } else {
        MEMORY_TAG
    };
    let top = match edge {
        Edge::Top => rect.top(),
        Edge::Foot => rect.bottom() - size,
    };
    Rect::from_min_size(pos2(x, top), egui::vec2(size, size))
}

/// Draws a cue point's mark in `colour`: its line, and at its edge a tag in
/// the shape of its type (`cue_look::shape`), with its pad's number; a loop
/// also lays a band over its length. The tag's place, when it shows.
pub fn cue_point(
    painter: &egui::Painter,
    rect: Rect,
    window: (f64, f64),
    cue: CueAt,
    colour: Color32,
) -> Option<Rect> {
    let shape = crate::cue_look::shape(cue.kind);
    if shape == crate::cue_look::Shape::Loop
        && cue.len_s > 0.0
        && let Some(span) = loop_span(rect, window, (cue.start_s, cue.start_s + cue.len_s))
    {
        painter.rect_filled(span, 0.0, colour.gamma_multiply(LOOP_FILL));
        let band = match cue.edge {
            Edge::Top => span.with_max_y(span.top() + LOOP_BAND),
            Edge::Foot => span.with_min_y(span.bottom() - LOOP_BAND),
        };
        painter.rect_filled(band, 0.0, colour);
    }
    let x = x_of(rect, window, cue.start_s);
    if x < rect.left() || x > rect.right() {
        return None;
    }
    marker(
        painter,
        rect,
        x,
        colour,
        if cue.pad.is_some() { 1.5 } else { 1.0 },
    );
    let tag = tag_rect(rect, x, cue.pad.is_some(), cue.edge);
    paint_tag(painter, tag, (cue.kind, cue.pad), colour);
    Some(tag)
}

/// Paints a cue's tag in `tag`: the shape of its type (`cue_look::shape`)
/// in `colour`, with the number of its pad when it has one.
pub fn paint_tag(
    painter: &egui::Painter,
    tag: Rect,
    (kind, pad): (fades_engine::CueKind, Option<usize>),
    colour: Color32,
) {
    use crate::cue_look::Shape;
    let (l, t, r, b) = (tag.left(), tag.top(), tag.right(), tag.bottom());
    // A fade's low end: with a number, high enough to hold it.
    let low = if pad.is_some() { tag.center().y } else { b };
    // Where the number sits inside the shape, as fractions of the tag.
    let (points, number_at) = match crate::cue_look::shape(kind) {
        Shape::Flag | Shape::Loop | Shape::Grid => (None, (0.5, 0.5)),
        Shape::Load => (
            Some(vec![pos2(l, t), pos2(r, tag.center().y), pos2(l, b)]),
            (0.35, 0.5),
        ),
        Shape::FadeIn => (
            Some(vec![pos2(l, b), pos2(l, low), pos2(r, t), pos2(r, b)]),
            (0.6, 0.6),
        ),
        Shape::FadeOut => (
            Some(vec![pos2(l, t), pos2(r, low), pos2(r, b), pos2(l, b)]),
            (0.4, 0.6),
        ),
        Shape::Drop => (
            Some(vec![pos2(l, t), pos2(r, t), pos2(tag.center().x, b)]),
            (0.5, 0.32),
        ),
        Shape::Section => {
            let inset = tag.width() / 4.0;
            let step = vec![
                pos2(l + inset, t),
                pos2(r - inset, t),
                pos2(r, b),
                pos2(l, b),
            ];
            (Some(step), (0.5, 0.6))
        }
        Shape::Break => {
            let middle = tag.center();
            let diamond = vec![
                pos2(middle.x, t),
                pos2(r, middle.y),
                pos2(middle.x, b),
                pos2(l, middle.y),
            ];
            (Some(diamond), (0.5, 0.5))
        }
    };
    let size = tag.width() * if points.is_some() { NUMBER.1 } else { NUMBER.0 };
    match points {
        Some(points) => {
            painter.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
        }
        None => {
            painter.rect_filled(tag, 0.0, colour);
        }
    }
    if let Some(pad) = pad {
        let at = pos2(
            l + number_at.0 * tag.width(),
            t + number_at.1 * tag.height(),
        );
        painter.text(
            at,
            egui::Align2::CENTER_CENTER,
            (pad + 1).to_string(),
            egui::FontId::monospace(size),
            crate::toolkit::ink::on(colour),
        );
    }
}

/// How strongly a loop cue's band tints the waveform under it.
const LOOP_FILL: f32 = 0.14;

/// Writes a cue's name after its tag at `edge`, cut to `room` (nothing when not even
/// a letter fits).
pub fn cue_name(
    painter: &egui::Painter,
    (tag, edge): (Rect, Edge),
    name: &str,
    room: f32,
    colour: Color32,
) {
    let font = egui::FontId::proportional(10.5);
    let fits = |text: &str| {
        painter
            .layout_no_wrap(text.to_owned(), font.clone(), colour)
            .size()
            .x
            <= room
    };
    let shown = crate::cue_look::crop(name, fits);
    if !shown.is_empty() {
        let (y, align) = match edge {
            Edge::Top => (tag.top(), egui::Align2::LEFT_TOP),
            Edge::Foot => (tag.bottom(), egui::Align2::LEFT_BOTTOM),
        };
        painter.text(pos2(tag.right() + NAME_GAP, y), align, shown, font, colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_shows_until_out_closes_the_loop() {
        assert_eq!(pending_loop_in(Some(2.0), None), Some(2.0));
        assert_eq!(
            pending_loop_in(Some(2.0), Some(4.0)),
            None,
            "the loop shows"
        );
        assert_eq!(pending_loop_in(None, None), None);
    }

    #[test]
    fn a_hotcue_s_tag_is_bigger_than_a_memory_cue_s_and_starts_at_its_line() {
        let rect = Rect::from_min_max(pos2(0.0, 20.0), pos2(100.0, 60.0));
        let hotcue = tag_rect(rect, 30.0, true, Edge::Top);
        assert_eq!((hotcue.left(), hotcue.top()), (30.0, 20.0));
        assert_eq!(hotcue.width(), TAG);
        assert!(tag_rect(rect, 30.0, false, Edge::Top).width() < TAG);
        assert_eq!(tag_rect(rect, 30.0, true, Edge::Foot).bottom(), 60.0);
        let low = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 20.0));
        assert_eq!(tag_rect(low, 30.0, true, Edge::Top).width(), LOW_TAG);
    }

    /// Every colour a hotcue's tag can have, with the type it stands for.
    fn tag_looks() -> Vec<(fades_engine::CueKind, Color32)> {
        use fades_analysis::section_map::PartKind;
        use fades_engine::CueKind;
        let kinds = [
            CueKind::Cue,
            CueKind::Loop,
            CueKind::Load,
            CueKind::FadeIn,
            CueKind::FadeOut,
            CueKind::Grid,
            CueKind::Drop,
            CueKind::Break,
        ];
        let parts = [
            PartKind::Intro,
            PartKind::Groove,
            PartKind::Build,
            PartKind::Drop,
            PartKind::Down,
            PartKind::Break,
            PartKind::Vocal,
            PartKind::Chorus,
            PartKind::Bridge,
            PartKind::Outro,
        ];
        let sections = std::iter::once(None).chain(parts.map(Some));
        kinds
            .into_iter()
            .map(|kind| (kind, crate::theme::cue_type(kind)))
            .chain(sections.map(|part| (CueKind::Section, crate::theme::section(part))))
            .collect()
    }

    #[test]
    fn the_number_on_a_hotcue_s_tag_reads_on_every_colour() {
        use crate::toolkit::ink;
        for (kind, colour) in tag_looks() {
            let ratio = ink::ratio(ink::on(colour), colour);
            assert!(ratio >= ink::BODY_RATIO, "{kind:?} {colour:?}: {ratio}");
        }
    }

    /// Every hotcue tag on a tall and a low waveform, at twice the pixels.
    #[test]
    #[ignore = "writes a picture; set FADES_TAG_SHOT=<file.png>"]
    fn picture_of_the_tags() {
        let to = std::path::PathBuf::from(
            fades_formats::env::var_os("FADES_TAG_SHOT").expect("FADES_TAG_SHOT"),
        );
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::fonts());
        ctx.set_pixels_per_point(2.0);
        let size = egui::vec2(640.0, 110.0);
        let mut textures = crate::test_pictures::Textures::default();
        let mut shapes = Vec::new();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                let painter = ui.painter();
                for (top, height, edge) in [(4.0, 60.0, Edge::Foot), (80.0, 22.0, Edge::Top)] {
                    for (n, (kind, colour)) in tag_looks().into_iter().enumerate() {
                        let at = pos2(8.0 + n as f32 * 33.0, top);
                        let rect = Rect::from_min_size(at, egui::vec2(28.0, height));
                        painter.rect_filled(rect, 0.0, Color32::from_rgb(20, 60, 60));
                        let cue = CueAt {
                            start_s: 0.2,
                            len_s: 0.0,
                            kind,
                            pad: Some(n % 8),
                            edge,
                        };
                        cue_point(painter, rect, (0.0, 1.0), cue, colour);
                    }
                }
            });
            textures.take(out.textures_delta);
            shapes = out.shapes;
        }
        let prims = ctx.tessellate(shapes, 2.0);
        let size = ((size.x * 2.0) as usize, (size.y * 2.0) as usize);
        let mut px = vec![[0.0f32; 4]; size.0 * size.1];
        crate::test_pictures::fill(&mut px, size, &prims, (2.0, &textures));
        crate::test_pictures::image(&px, size).save(to).unwrap();
    }

    #[test]
    fn a_cue_point_shows_only_inside_the_window_but_a_loop_s_band_reaches_in() {
        use fades_engine::CueKind;
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 10.0));
        let cue = |start_s, kind| CueAt {
            start_s,
            len_s: 4.0,
            kind,
            pad: Some(0),
            edge: Edge::Top,
        };
        let ctx = egui::Context::default();
        let mut tags = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter_at(rect);
            let white = Color32::WHITE;
            tags.push(cue_point(
                &painter,
                rect,
                (0.0, 10.0),
                cue(2.0, CueKind::Load),
                white,
            ));
            tags.push(cue_point(
                &painter,
                rect,
                (5.0, 15.0),
                cue(2.0, CueKind::Loop),
                white,
            ));
        });
        output.textures_delta.clear();
        assert_eq!(tags[0].map(|t| t.left()), Some(20.0));
        assert_eq!(tags[1], None, "its line is left of the window");
        let band = output.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Rect(r) => {
                r.rect.left().abs() < 1e-3 && (r.rect.right() - 10.0).abs() < 1e-3
            }
            _ => false,
        });
        assert!(band, "the loop's band from the window's edge to its end");
    }

    #[test]
    fn a_playing_loop_shows_brighter_than_one_only_set() {
        let on = loop_look(true);
        let set = loop_look(false);
        assert!(on.fill.a() > set.fill.a(), "a stronger tint");
        assert!(on.edge.width > set.edge.width, "wider ends");
        assert!(on.edge.color.a() > set.edge.color.a(), "brighter ends");
        assert_eq!(on.edge.color, crate::toolkit::LOOP, "the loop colour");
    }

    /// The fills and the brackets `loop_region` paints for a loop.
    fn loop_shapes(window: (f64, f64), active: bool) -> (Vec<Rect>, Vec<Vec<Pos2>>) {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 10.0));
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter_at(rect);
            loop_region(&painter, rect, window, (2.0, 4.0), active);
        });
        output.textures_delta.clear();
        let look = loop_look(active);
        let mut fills = Vec::new();
        let mut ends = Vec::new();
        for s in output.shapes {
            match s.shape {
                egui::Shape::Rect(r) if r.fill == look.fill => fills.push(r.rect),
                egui::Shape::Path(p) if (p.stroke.width - look.edge.width).abs() < 1e-6 => {
                    ends.push(p.points);
                }
                _ => {}
            }
        }
        (fills, ends)
    }

    #[test]
    fn a_loop_tints_its_span_and_brackets_both_ends() {
        let (fills, ends) = loop_shapes((0.0, 10.0), true);
        assert_eq!(fills.len(), 1);
        assert_eq!((fills[0].left(), fills[0].right()), (20.0, 40.0));
        assert_eq!(ends.len(), 2, "a bracket at each end");
        let xs: Vec<f32> = ends.iter().map(|p| p[1].x).collect();
        assert_eq!(xs, vec![21.0, 39.0], "inside the loop by half the width");
        assert!(ends[0][0].x > ends[0][1].x, "the start's ticks point in");
        assert!(ends[1][0].x < ends[1][1].x, "the end's ticks point in");
        let (_, cut) = loop_shapes((3.0, 13.0), false);
        assert_eq!(cut.len(), 1, "only the end that shows");
    }

    #[test]
    fn the_loop_span_is_cut_to_what_shows() {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 10.0));
        let span = loop_span(rect, (0.0, 10.0), (2.0, 4.0)).unwrap();
        assert_eq!((span.left(), span.right()), (20.0, 40.0));
        let cut = loop_span(rect, (0.0, 10.0), (8.0, 14.0)).unwrap();
        assert_eq!((cut.left(), cut.right()), (80.0, 100.0));
        assert!(loop_span(rect, (0.0, 10.0), (12.0, 14.0)).is_none());
    }

    #[test]
    fn dragging_the_waveform_moves_the_track_with_the_pointer() {
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 10.0));
        assert!((drag_seconds(rect, (10.0, 14.0), 25.0) + 1.0).abs() < 1e-9);
        assert!((drag_seconds(rect, (10.0, 14.0), -50.0) - 2.0).abs() < 1e-9);
        assert!(drag_seconds(rect, (10.0, 14.0), 0.0).abs() < 1e-9);
    }

    #[test]
    fn overview_follows_the_track() {
        let rate = 44_100usize;
        let samples: Vec<f32> = (0..2 * rate)
            .flat_map(|i| {
                let s = if i < rate {
                    0.0
                } else {
                    (TAU * 60.0 * i as f32 / rate as f32).sin() * 0.8
                };
                [s, s]
            })
            .collect();
        let peaks = Peaks::compute(&Track::from_stereo(rate as u32, samples));
        let o = peaks.overview(10);
        assert_eq!(o.len(), 10 * fades_library::overview::STRIDE);
        assert_eq!(o[0], 0, "silent start");
        let end = fades_library::overview::STRIDE * 8;
        assert!(o[end] > 150, "loud end: {}", o[end]);
        assert!(o[end + 1] > o[end + 3], "low band over high");
        assert!(
            o[end + 4] <= o[end + 1],
            "a band's mean is not over its peak"
        );

        for direct in [true, false] {
            let style = WaveStyle {
                mode: WaveMode::Spectrum,
                colors: [
                    Color32::from_rgb(200, 40, 40),
                    Color32::from_rgb(40, 200, 40),
                    Color32::from_rgb(40, 40, 200),
                ],
                direct,
            };
            let step = peaks.bins.len() as f64 * peaks.bin_s / 10.0;
            for c in 8..10 {
                let window = (c as f64 * step, (c + 1) as f64 * step);
                let image = peaks.density.image(window, 1, style.colors, style.direct);
                let deck = image
                    .pixels
                    .iter()
                    .max_by_key(|p| p.a())
                    .map(|p| {
                        let [r, g, b, _] = p.to_srgba_unmultiplied();
                        [r, g, b]
                    })
                    .unwrap();
                let small = overview_column(&o, c, &style, glow::Reference::default())[0].centre;
                let small = [small.r(), small.g(), small.b()];
                assert!(
                    deck.iter().zip(small).all(|(x, y)| x.abs_diff(y) <= 24),
                    "column {c}, direct {direct}: deck {deck:?}, list {small:?}"
                );
            }
        }
        assert_eq!(Peaks::default().overview(10), Vec::<u8>::new());
    }

    #[test]
    fn bands_follow_the_spectrum() {
        let rate = 44_100;
        let tone = |hz: f32| -> Vec<f32> {
            (0..rate)
                .flat_map(|i| {
                    let s = (TAU * hz * i as f32 / rate as f32).sin() * 0.5;
                    [s, s]
                })
                .collect()
        };
        let low = Peaks::compute(&Track::from_stereo(rate as u32, tone(60.0)));
        let high = Peaks::compute(&Track::from_stereo(rate as u32, tone(8_000.0)));
        let b = low.bands(0.2, 0.8);
        assert!(b[0] > b[1] && b[0] > b[2], "60 Hz is low: {b:?}");
        let b = high.bands(0.2, 0.8);
        assert!(b[2] > b[0] && b[2] > b[1], "8 kHz is high: {b:?}");
        let p = low.band_peaks(0.2, 0.8);
        assert!(
            p[0] > 0.4 && p[1] < 0.6 * p[0] && p[2] < 0.05,
            "60 Hz peaks: {p:?}"
        );
        let p = high.band_peaks(0.2, 0.8);
        assert!(p[2] > 0.3 && p[0] < 0.05, "8 kHz peaks: {p:?}");
        let t = crate::theme::DARK;
        let low = spectral_color(t.wave, [1.0, 0.0, 0.0]);
        let diff = |a: Color32, b: Color32| {
            (0..3)
                .map(|i| a.to_array()[i].abs_diff(b.to_array()[i]))
                .max()
                .unwrap()
        };
        assert!(diff(low, t.wave[0]) <= 3, "{low:?}");
        assert_eq!(spectral_color(t.wave, [0.0, 0.0, 1.0]), t.wave[2]);
        let half = spectral_color(t.wave, [0.5, 0.5, 0.0]);
        assert!(diff(half, t.wave[0].lerp_to_gamma(t.wave[1], 0.5)) <= 40);
        let top = vivid(half).to_array()[..3].iter().copied().max();
        assert_eq!(top, Some(255), "the spectrum's hue at full brightness");
        assert_eq!(vivid(Color32::BLACK), Color32::BLACK);
    }

    #[test]
    fn palettes_give_three_colours_and_custom_uses_settings() {
        let t = crate::theme::DARK;
        let custom = [[1, 2, 3], [4, 5, 6], [7, 8, 9]];
        let mut seen = std::collections::HashSet::new();
        for p in WavePalette::ALL {
            let c = p.colors(&t, custom);
            assert!(c[0] != c[1] && c[1] != c[2], "{}", p.name());
            if p != WavePalette::Custom {
                assert!(seen.insert(c.map(|c| c.to_array())), "{} repeats", p.name());
            }
        }
        assert_eq!(
            WavePalette::Custom.colors(&t, custom)[2],
            Color32::from_rgb(7, 8, 9)
        );
    }

    #[test]
    fn envelope_of_known_signal() {
        let mut samples = vec![0.0; FRAMES_PER_BIN * 2 * 3];
        samples[0] = 0.8;
        samples[FRAMES_PER_BIN * 2 * 2 + 1] = -0.6;
        let peaks = Peaks::compute(&Track::from_stereo(256, samples));
        assert_eq!(peaks.bins.len(), 3);
        assert_eq!(peaks.range(0.0, 1.0), (0.0, 0.4));
        assert_eq!(peaks.range(1.0, 2.0), (0.0, 0.0));
        assert_eq!(peaks.range(0.0, 3.0), (-0.3, 0.4));
        assert_eq!(peaks.range(5.0, 6.0), (0.0, 0.0));
        assert_eq!(peaks.range(-2.0, -1.0), (0.0, 0.0));
    }

    #[test]
    fn stems_split_the_height_of_the_mix_in_their_order() {
        let order = [0, 1, 2, 3];
        let bands = stem_stack(0.8, [0.4, 0.2, 0.2, 0.0], order).unwrap();
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
        assert!(close(bands[0], (0.0, 0.4)), "{bands:?}");
        assert!(close(bands[1], (0.4, 0.6)), "{bands:?}");
        assert!(close(bands[2], (0.6, 0.8)), "{bands:?}");
        assert!(close(bands[3], (0.8, 0.8)), "a silent stem takes no room");
        let reversed = stem_stack(0.8, [0.4, 0.2, 0.2, 0.0], [3, 2, 1, 0]).unwrap();
        assert!(
            close(reversed[0], (0.4, 0.8)),
            "the first stem in order sits outside"
        );
        assert!(close(reversed[2], (0.0, 0.2)), "{reversed:?}");
        let loud = stem_stack(1.7, [1.0; 4], order).unwrap();
        assert!((loud[3].1 - 1.0).abs() < 1e-6, "never over the edge");
        assert_eq!(stem_stack(0.5, [0.0; 4], order), None, "not separated yet");
        assert_eq!(stem_stack(0.0, [0.3; 4], order), None, "silence");
    }

    #[test]
    fn the_stems_mode_shows_the_bands_without_stems() {
        let style = |mode| WaveStyle {
            mode,
            colors: [Color32::RED, Color32::GREEN, Color32::BLUE],
            direct: false,
        };
        let levels = [0.6, 0.3, 0.1];
        assert_eq!(
            layers(
                &style(WaveMode::Stems),
                (levels, levels),
                (-0.6, 0.6),
                glow::Reference::default()
            ),
            layers(
                &style(WaveMode::ThreeBand),
                (levels, levels),
                (-0.6, 0.6),
                glow::Reference::default()
            )
        );
        assert!(WaveMode::ALL.contains(&WaveMode::Stems));
    }

    #[test]
    fn an_outline_filled_part_by_part_equals_the_whole() {
        let mut samples = vec![0.0; FRAMES_PER_BIN * 2 * 3];
        samples[0] = 0.8;
        samples[FRAMES_PER_BIN * 2 * 2 + 1] = -0.6;
        let whole = Peaks::compute(&Track::from_stereo(256, samples.clone()));
        let mut parts = Peaks::silent(FRAMES_PER_BIN * 3, 256);
        assert_eq!(parts.range(0.0, 3.0), (0.0, 0.0), "nothing yet");
        let half = FRAMES_PER_BIN * 2;
        parts.fill(FRAMES_PER_BIN * 2, &samples[2 * half..]);
        parts.fill(0, &samples[..2 * half]);
        assert_eq!(parts.bins, whole.bins);
        assert_eq!(parts.range(0.0, 3.0), (-0.3, 0.4));
    }

    #[test]
    fn scrolling_columns_keep_their_stretch_and_move_by_whole_pixels() {
        let rect = Rect::from_min_size(pos2(10.25, 0.0), egui::vec2(800.0, 80.0));
        let span = 8.0;
        let window = |p: f64| (p - span * 0.35, p + span * 0.65);
        let step = span / 800.0;
        let mut seen = std::collections::HashMap::new();
        // A playhead moving a fraction of a column per frame.
        for frame in 0..200 {
            let p = 30.0 + f64::from(frame) * 0.0037;
            let w = window(p);
            let cols: Vec<_> = columns(rect, w, 2.0).collect();
            assert_eq!(cols[0].0, rect.left(), "the first column at the left edge");
            assert!(
                cols.iter()
                    .all(|c| c.0 >= rect.left() && c.0 < rect.right())
            );
            assert!(cols.len() >= 800 && cols.len() <= 801, "{}", cols.len());
            for &(x, t0, t1) in &cols[1..] {
                // On the track's own grid of columns, a column wide.
                let k = (t0 / step).round();
                assert!((t0 - k * step).abs() < 1e-9 && (t1 - t0 - step).abs() < 1e-12);
                // Within half a screen pixel of where its stretch starts,
                // on whole screen pixels from one frame to the next.
                assert!((x - x_of(rect, w, t0)).abs() <= 0.25 + 1e-3, "{x} {t0}");
                let shifted = x - rect.left();
                if let Some(before) = seen.insert(k as i64, shifted) {
                    let moved = (before - shifted) * 2.0;
                    assert!((moved - moved.round()).abs() < 1e-3, "{moved}");
                }
            }
        }
        // No window, no columns.
        assert_eq!(columns(rect, (5.0, 5.0), 2.0).count(), 0);
    }

    /// Ten seconds of a bass tone whose level swells, so every cut of a
    /// column shows in its picture.
    fn swelling_peaks() -> Peaks {
        let rate = 8_000u32;
        let samples = (0..rate as usize * 10)
            .flat_map(|i| {
                let t = i as f32 / rate as f32;
                let level = 0.2 + 0.6 * (t * 3.1).sin().abs();
                let s = (t * 90.0 * std::f32::consts::TAU).sin() * level;
                [s, s]
            })
            .collect();
        Peaks::compute(&Track::from_stereo(rate, samples))
    }

    fn density_of(peaks: &Peaks, rect: Rect, window: (f64, f64)) -> egui::ColorImage {
        let pixels = spectro::Pixels::of(rect, window, 2.0).unwrap();
        peaks.density.image_on_grid(
            (pixels.first, pixels.step),
            pixels.count,
            [Color32::RED, Color32::GREEN, Color32::BLUE],
            false,
        )
    }

    #[test]
    fn the_density_picture_keeps_its_columns_while_the_track_scrolls() {
        let peaks = swelling_peaks();
        let rect = Rect::from_min_size(pos2(10.0, 0.0), egui::vec2(300.0, 100.0));
        let span = 4.0;
        let step = span / 600.0;
        let at = |from: f64| density_of(&peaks, rect, (from, from + span));
        let base = at(2.0);
        // A third of a pixel on: the very same picture, not one cut afresh.
        assert_eq!(base.pixels, at(2.0 + step * 0.3).pixels);
        // Two whole pixels on: the picture moved two columns, unchanged.
        let moved = at(2.0 + step * 2.0);
        let rows = base.size[1];
        let width = base.size[0];
        for y in 0..rows {
            for x in 0..width - 2 {
                assert_eq!(
                    base.pixels[y * width + x + 2],
                    moved.pixels[y * width + x],
                    "row {y}, column {x}"
                );
            }
        }
        // The picture is not empty, and the old cut (the window's own start
        // at every frame) differs from the grid's: the shimmer.
        assert!(base.pixels.iter().any(|p| p.a() > 0));
        let cut = |from: f64| {
            peaks.density.image(
                (from, from + span),
                width,
                [Color32::RED, Color32::GREEN, Color32::BLUE],
                false,
            )
        };
        assert_ne!(cut(2.0).pixels, cut(2.0 + step * 0.3).pixels);
    }

    /// One bin: a click of 0.8 in its first frame, silence after.
    fn a_click_in_a_bin() -> Track {
        let mut samples = vec![0.0; FRAMES_PER_BIN * 2];
        samples[0] = 0.8;
        samples[1] = 0.8;
        Track::from_stereo(256, samples)
    }

    #[test]
    fn the_samples_give_a_columns_outline() {
        let audio = a_click_in_a_bin();
        assert_eq!(sample_range(&audio, 0.0, 0.1), Some((0.0, 0.8)));
        assert_eq!(sample_range(&audio, 0.5, 0.6), Some((0.0, 0.0)), "silence");
        assert_eq!(sample_range(&audio, -0.2, 0.002), Some((0.0, 0.8)));
        assert_eq!(sample_range(&audio, 1.5, 2.0), None, "after the end");
        assert_eq!(sample_range(&audio, -1.0, -0.5), None, "before the start");
    }

    #[test]
    fn zoomed_in_past_a_bin_the_samples_shape_the_column() {
        let audio = a_click_in_a_bin();
        let peaks = Peaks::compute(&audio);
        let style = |mode| WaveStyle {
            mode,
            colors: [Color32::RED, Color32::GREEN, Color32::BLUE],
            direct: false,
        };
        for mode in WaveMode::ALL {
            let style = style(mode);
            // A column as long as the bin: the bins alone.
            assert_eq!(
                fine_column((&peaks, &audio), &style, 0.0, 1.0),
                column(&peaks, &style, 0.0, 1.0),
                "{mode:?}"
            );
            // A tenth of the bin: the click, then the silence after it.
            let click = fine_column((&peaks, &audio), &style, 0.0, 0.1);
            assert!(!click.is_empty(), "{mode:?}");
            let after = fine_column((&peaks, &audio), &style, 0.5, 0.6);
            assert!(
                after.iter().all(|l| l.top == 0.0 && l.bottom == 0.0) || after.is_empty(),
                "{mode:?}: {after:?}"
            );
            assert!(
                !column(&peaks, &style, 0.5, 0.6).is_empty(),
                "the bin alone draws the click there"
            );
        }
    }

    #[test]
    fn refining_keeps_the_bands_within_the_bins() {
        let layers = vec![
            Layer::solid(0.6, -0.6, Color32::RED),
            Layer::solid(0.3, -0.3, Color32::GREEN),
        ];
        let half = refined(
            layers.clone(),
            WaveMode::ThreeBand,
            (-0.8, 0.8),
            (-0.4, 0.2),
        );
        assert_eq!(
            half,
            vec![
                Layer::solid(0.3, -0.3, Color32::RED),
                Layer::solid(0.15, -0.15, Color32::GREEN)
            ]
        );
        assert_eq!(
            refined(layers.clone(), WaveMode::ThreeBand, (0.0, 0.0), (0.0, 0.5)),
            layers,
            "silent bins: as they are"
        );
        let outline = refined(
            vec![Layer::solid(0.8, -0.8, Color32::RED)],
            WaveMode::Mono,
            (-0.8, 0.8),
            (-0.1, 0.3),
        );
        assert_eq!(outline, vec![Layer::solid(0.3, -0.1, Color32::RED)]);
        assert_eq!(
            refined(outline, WaveMode::Spectrum, (-0.8, 0.8), (0.0, 0.0)),
            Vec::new(),
            "silence: nothing"
        );
    }
}
