//! The dimensions tracks are matched on, in the order the cards show them.

/// What a dimension compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Tempo, against the playing track's, at half and double too.
    Tempo,
    /// Key on the wheel of fifths, against the playing track's.
    Key,
    /// Shared genre words, the rarer the stronger.
    Genre,
    /// The same record label.
    Label,
    /// The styles the similarity model hears, as a mix.
    Style,
    /// The sound vectors, as a whole.
    Similarity,
    /// A number, against a target.
    Scalar,
}

impl Kind {
    /// Whether it compares with the playing track, with no target of its own.
    pub fn relational(self) -> bool {
        !matches!(self, Self::Scalar)
    }
}

/// Where a dimension's numbers come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Tags,
    Heard,
    Signal,
    Shape,
}

impl Group {
    pub const ALL: [Self; 4] = [Self::Tags, Self::Heard, Self::Signal, Self::Shape];

    pub fn title(self) -> &'static str {
        match self {
            Self::Tags => "From the tags",
            Self::Heard => "Sound and mood",
            Self::Signal => "Measured from the signal",
            Self::Shape => "Shape",
        }
    }
}

/// How a stored number is brought to 0..1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scale {
    /// Already 0..1.
    Unit,
    /// Multiplied, then held to 0..1.
    Gain(f64),
    /// From the 1..9 mood scales.
    Nine,
    /// From 0..5 stars.
    Stars,
    /// From a year, 1960..2030.
    Year,
    /// From days after today (so 0 or less), over the last `DAYS_BACK`.
    Day,
}

pub const YEARS: (f64, f64) = (1960.0, 2030.0);
/// How far back the import scale reaches, in days: twenty years. It ends
/// today, so its top always means the newest tracks.
pub const DAYS_BACK: f64 = 7305.0;

impl Scale {
    pub fn apply(self, v: f64) -> f64 {
        let unit = match self {
            Self::Unit => v,
            Self::Gain(g) => v * g,
            Self::Nine => (v - 1.0) / 8.0,
            Self::Stars => v / 5.0,
            Self::Year => (v - YEARS.0) / (YEARS.1 - YEARS.0),
            Self::Day => 1.0 + v / DAYS_BACK,
        };
        unit.clamp(0.0, 1.0)
    }
}

/// A dimension: its card, its numbers and its defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dim {
    pub key: &'static str,
    pub label: &'static str,
    /// The card's name when the label is too long.
    pub short: &'static str,
    pub group: Group,
    pub kind: Kind,
    /// The stored measure a scalar reads.
    pub measure: &'static str,
    pub scale: Scale,
    /// The card's colour, as a hue in degrees.
    pub hue: u16,
    /// What low and high mean.
    pub poles: (&'static str, &'static str),
    /// Whether it has a card out of the box, or always.
    pub place: Place,
    /// How fast the score falls away from the target, on the 0..1 scale.
    pub sigma: Option<f64>,
    /// Whether the 0..1 scale means the same in every library; otherwise
    /// the spread is read over the library's own range.
    pub absolute: bool,
    /// The target out of the box, 0..100.
    pub value: u8,
    /// Whether the target follows the playing track out of the box.
    pub sync: bool,
    pub about: &'static str,
}

/// How fast a scalar's score falls away from its target, unless the
/// dimension says otherwise.
pub const SIGMA: f64 = 0.40;

/// Whether a dimension has a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// When the User asks for it.
    Offered,
    /// Out of the box.
    Starred,
    /// Always.
    Locked,
}

impl Dim {
    /// On the cards out of the box.
    pub fn starred(&self) -> bool {
        self.place != Place::Offered
    }

    /// Always on the cards.
    pub fn locked(&self) -> bool {
        self.place == Place::Locked
    }

    pub fn name(&self) -> &'static str {
        if self.short.is_empty() {
            self.label
        } else {
            self.short
        }
    }

    pub fn sigma(&self) -> f64 {
        self.sigma.unwrap_or(SIGMA)
    }

    /// The strength a dimension gets when switched on, 0..100.
    pub fn default_strength(&self) -> u8 {
        match self.kind {
            Kind::Similarity => 60,
            Kind::Scalar => 30,
            _ => 50,
        }
    }
}

const fn dim(key: &'static str, label: &'static str, group: Group, kind: Kind) -> Dim {
    Dim {
        key,
        label,
        short: "",
        group,
        kind,
        measure: "",
        scale: Scale::Unit,
        hue: 0,
        poles: ("", ""),
        place: Place::Offered,
        sigma: None,
        absolute: true,
        value: 50,
        sync: true,
        about: "",
    }
}

const fn scalar(
    key: &'static str,
    label: &'static str,
    group: Group,
    measure: &'static str,
) -> Dim {
    let mut d = dim(key, label, group, Kind::Scalar);
    d.measure = measure;
    d
}

macro_rules! with {
    ($d:expr, $($field:ident: $value:expr),* $(,)?) => {{
        let mut d = $d;
        $(d.$field = $value;)*
        d
    }};
}

use Group::{Heard, Shape, Signal, Tags};

/// Every dimension, in card order.
pub const DIMS: [Dim; 37] = [
    with!(dim("bpm", "BPM / Tempo", Tags, Kind::Tempo), hue: 150, poles: ("slower", "faster"), place: Place::Locked,
        about: "The tempo, against the playing track's. Full score within a few percent, then falling away. Half and double tempo count too: a 70 BPM track can follow a 140 one."),
    with!(dim("key", "Key (harmonic)", Tags, Kind::Key), hue: 150, poles: ("distant", "in key"), place: Place::Locked,
        about: "Closeness on the wheel of fifths to the playing track's key. Click the card to go from Key to Key-T to off: Key-T also takes tracks that land in key once the deck's key is shifted, up to three semitones. A semitone is seven places round the wheel; each one costs a little, so a track that already fits still wins, and the column shows the shift."),
    with!(scalar("rating", "Rating", Tags, "rating"), scale: Scale::Stars, hue: 48, poles: ("any", "5★"), place: Place::Starred, value: 100, sync: false,
        about: "Your star rating. Starts set to 5★, so better-rated tracks rank higher; move it to aim elsewhere."),
    with!(dim("genre", "Genre", Tags, Kind::Genre), hue: 218, poles: ("any genre", "same genre"), place: Place::Starred,
        about: "The track's genre: the genres and styles of its online release match when it has one, else its genre tag (web addresses and 'Other' count as no genre). Matched on shared words, the rarer the stronger."),
    with!(dim("label", "Label", Tags, Kind::Label), hue: 300, poles: ("other label", "same label"),
        about: "The record label: the tag's, or the online release match's when the tag has none. The same label scores full, another none; names are tidied first ('Planet Rhythm Records' is 'Planet Rhythm'), and distributors and web addresses are not labels."),
    with!(scalar("year", "Release Year", Tags, "year"), short: "Year", scale: Scale::Year, hue: 45, poles: ("older", "newer"), sigma: Some(3.0 / 70.0), absolute: false,
        about: "When the record came out: the original year of its online release match (not a reissue's), else the release date of its tags. Follows the playing track by default (full score in the same year, falling away over a few years); set a target for an era."),
    with!(scalar("imported", "Import Date", Tags, "import_day"), short: "Imported", scale: Scale::Day, hue: 160, poles: ("added long ago", "added recently"), place: Place::Starred, sigma: Some(30.0 / DAYS_BACK), absolute: false,
        about: "When the track entered your collection. Follows the playing track by default: tracks added in the same weeks tend to belong together, falling away over a month or two. Set a target to favour recent or old additions: the right end is today, the left end twenty years ago."),
    with!(scalar("party", "Party / Energy", Heard, "mood_party"), hue: 28, poles: ("chill", "peak"), place: Place::Starred,
        about: "How much the similarity model hears 'energetic party music, club banger, festival' rather than its opposite. A probability, 0 to 1."),
    with!(scalar("valence", "Mood / Valence", Heard, "valence"), scale: Scale::Nine, hue: 322, poles: ("dark", "uplifting"), place: Place::Starred,
        about: "How positive the track feels, from dark and sad to euphoric: the similarity model places it on a 1 to 9 scale between described moods."),
    with!(dim("similarity", "Similarity", Heard, Kind::Similarity), hue: 265, poles: ("different", "sounds like current"), place: Place::Starred,
        about: "Overall 'sounds like', from the sound vectors of the similarity model. Bundles timbre, genre and mood into one learned vector."),
    with!(dim("style", "Style", Heard, Kind::Style), hue: 292, poles: ("any style", "same style"),
        about: "The styles the similarity model hears in the audio (not the genre tag), matched on their mix."),
    with!(scalar("happy", "Happy", Heard, "mood_happy"), hue: 48, poles: ("somber", "joyful"),
        about: "Probability the similarity model hears happy, cheerful, uplifting music. Close to Valence, as a yes or no question."),
    with!(scalar("relaxed", "Relaxed", Heard, "mood_relaxed"), hue: 170, poles: ("tense", "calm"),
        about: "Probability the similarity model hears calm, peaceful, chill music."),
    with!(scalar("aggressive", "Aggressive", Heard, "mood_aggressive"), hue: 8, poles: ("smooth", "intense"),
        about: "Probability the similarity model hears hard, heavy, intense music: the industrial and hard techno end."),
    with!(scalar("arousal", "Arousal / Drive", Heard, "arousal"), scale: Scale::Nine, hue: 340, poles: ("low", "high energy"),
        about: "How much drive the track has, from sleepy to pounding: the similarity model places it on a 1 to 9 scale between described energy levels. Close to Party, without the club framing."),
    with!(scalar("vocal", "Vocal presence", Heard, "is_vocal"), hue: 300, poles: ("instrumental", "vocal"),
        about: "Probability the similarity model hears a lead voice or singing. Low for instrumentals."),
    with!(scalar("electronic", "Electronic", Heard, "is_electronic"), hue: 210, poles: ("acoustic", "synth"),
        about: "Probability the similarity model hears synths and drum machines rather than acoustic instruments."),
    with!(scalar("melodic", "Melodic / Rhythmic", Signal, "melodic"), hue: 188, poles: ("percussive", "melodic"), place: Place::Starred,
        about: "Share of the sound that is tonal (chords, leads, pads) rather than drums: the audio split into its sustained and struck parts over 30 s from the middle of the track."),
    with!(scalar("brightness", "Brightness", Signal, "spectral_centroid"), scale: Scale::Gain(3.0), hue: 55, poles: ("warm", "bright"), absolute: false,
        about: "Where the sound's weight sits in the spectrum, its centre of mass. Low for warm, dark mixes; high for bright, trebly ones."),
    with!(scalar("hfc", "HF Content", Signal, "hfc"), scale: Scale::Gain(1.0), hue: 70, poles: ("dull", "crisp"), absolute: false,
        about: "Mean spectral energy above 5 kHz. Brightness is the spectrum's centre of mass; this is the raw high band (hi-hats, attacks, air)."),
    with!(scalar("low_energy", "Bass Energy", Signal, "low_energy"), scale: Scale::Gain(1.0), hue: 15, poles: ("thin", "bass-heavy"), absolute: false,
        about: "Mean spectral energy below 200 Hz: the absolute bass level."),
    with!(scalar("mid_energy", "Mid Energy", Signal, "mid_energy"), scale: Scale::Gain(1.0), hue: 50, poles: ("hollow", "full-bodied"), absolute: false,
        about: "Mean spectral energy from 200 Hz to 5 kHz: the body, presence and harmonics of most instruments."),
    with!(scalar("bassiness", "Bassiness", Signal, "bassiness"), hue: 10, poles: ("top-heavy", "bass-heavy"),
        about: "Share of the spectral energy below 200 Hz. Independent of level: two tracks with the same tonal balance score the same however loud they are."),
    with!(scalar("low_dynamics", "Bass Dynamics", Signal, "low_dynamics"), short: "Bass±", scale: Scale::Gain(1.0), hue: 20, poles: ("steady bass", "pumping"), absolute: false,
        about: "How much the bass band (below 200 Hz) moves. High for a pulsing, pumping kick; low for a held or absent bass."),
    with!(scalar("mid_dynamics", "Mid Dynamics", Signal, "mid_dynamics"), short: "Mid±", scale: Scale::Gain(1.0), hue: 55, poles: ("sustained", "expressive"), absolute: false,
        about: "How much the body band (200 Hz to 5 kHz) moves. High for big builds and drops or call and response."),
    with!(scalar("high_dynamics", "Hi Dynamics", Signal, "high_dynamics"), short: "Hi±", scale: Scale::Gain(1.0), hue: 75, poles: ("smooth highs", "percussive"), absolute: false,
        about: "How much the air band (above 5 kHz) moves. High for busy hi-hats or sharp transients; low for a filtered, smooth top."),
    with!(scalar("danceability", "Danceability", Signal, "danceability"), hue: 130, poles: ("loose", "driving"),
        about: "How regular the pulse is: the peak of the onset pattern's self-similarity. Nearly every four-to-the-floor track scores high, so it separates little within one genre; Onset density says more."),
    with!(scalar("dynamics", "Dynamics", Signal, "dynamic_complexity"), scale: Scale::Gain(10.0), hue: 90, poles: ("flat", "dynamic"), absolute: false,
        about: "How much the overall level moves over the track. High for big breakdowns and drops, low for a track at one level throughout."),
    with!(scalar("loudness", "Loudness", Signal, "loudness"), scale: Scale::Gain(5.0), hue: 240, poles: ("quiet", "loud"), absolute: false,
        about: "The track's mean level. Distinct from Dynamics, which is how much the level moves."),
    with!(scalar("loop", "Loop", Shape, "loop_4bar"), hue: 20, poles: ("through-composed", "tight loop"),
        about: "How closely a four-bar phrase resembles the next one. High for a groove that repeats, low for a track that keeps moving."),
    with!(scalar("sameness", "Sameness", Shape, "sameness"), hue: 100, poles: ("goes somewhere", "stays put"),
        about: "How much the track sounds the same 32 bars later. High for a tool that runs unchanged, low for one built of distinct sections."),
    with!(scalar("evolution", "Evolution", Shape, "evolution"), scale: Scale::Gain(6.0), hue: 155, poles: ("static", "travels"), absolute: false,
        about: "How far the texture moves from one 16-bar block to the next."),
    with!(scalar("onset_density", "Onset density", Shape, "onset_density"), short: "Onsets", scale: Scale::Gain(0.09), hue: 15, poles: ("sparse", "busy"), absolute: false,
        about: "Note and drum onsets per bar: how busy the track is. Danceability says how regular the pulse is and reads high for nearly every techno record; this spans a factor of two across the same crate."),
    with!(scalar("sections", "Breaks", Shape, "sections_per_min"), scale: Scale::Gain(0.6), hue: 320, poles: ("none", "many"), absolute: false,
        about: "Section changes per minute: breaks, drops and build-ups, found on the bar grid."),
    with!(scalar("bass_density", "Bass density", Shape, "bass_notes_per_bar"), short: "Bass notes", scale: Scale::Gain(0.08), hue: 285, poles: ("sustained", "rolling"), absolute: false,
        about: "Bass notes per bar. Low for a held sub, high for a rolling sixteenth line."),
    with!(scalar("bass_range", "Bass range", Shape, "bass_range"), scale: Scale::Gain(0.06), hue: 125, poles: ("one note", "travels"), absolute: false,
        about: "Semitones the bassline covers. Near zero for the single-note bass under cold stab techno."),
    with!(scalar("bounce", "Bounce", Shape, "bounce"), scale: Scale::Gain(0.01), hue: 65, poles: ("flat", "bouncy"), absolute: false,
        about: "A bassline that is busy and travelling at once: density times range. Either alone is a rolling one-note bass or a sparse melodic one; together they are what a DJ hears as bounce. A first cut: treat it as a candidate rather than a settled measure."),
];

/// The dimension called `key`.
pub fn dim_of(key: &str) -> Option<&'static Dim> {
    DIMS.iter().find(|d| d.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_scalars_read_a_measure() {
        for (i, d) in DIMS.iter().enumerate() {
            assert!(DIMS[i + 1..].iter().all(|o| o.key != d.key), "{}", d.key);
            assert_eq!(d.kind == Kind::Scalar, !d.measure.is_empty(), "{}", d.key);
            assert!(!d.about.is_empty() && !d.poles.0.is_empty(), "{}", d.key);
        }
        let starred: Vec<&str> = DIMS.iter().filter(|d| d.starred()).map(|d| d.key).collect();
        assert_eq!(
            starred,
            [
                "bpm",
                "key",
                "rating",
                "genre",
                "imported",
                "party",
                "valence",
                "similarity",
                "melodic"
            ]
        );
    }

    #[test]
    fn scales_hold_to_the_unit_range() {
        assert_eq!(Scale::Nine.apply(5.0), 0.5);
        assert_eq!(Scale::Gain(10.0).apply(0.5), 1.0);
        assert_eq!(Scale::Stars.apply(4.0), 0.8);
        assert_eq!(Scale::Year.apply(1995.0), 0.5);
        assert_eq!(Scale::Unit.apply(-1.0), 0.0);
        assert_eq!(Scale::Day.apply(0.0), 1.0, "today");
        assert_eq!(Scale::Day.apply(-DAYS_BACK / 2.0), 0.5);
        assert_eq!(Scale::Day.apply(-2.0 * DAYS_BACK), 0.0, "older still");
        assert!((dim_of("year").unwrap().sigma() - 3.0 / 70.0).abs() < 1e-12);
        assert_eq!(dim_of("party").unwrap().sigma(), SIGMA);
    }
}
