use crate::matching::Matching;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Master {
    pub deck: usize,
    pub track_id: i64,
    pub bpm: Option<f64>,
}

/// "Next": the track list ranked against a deck's track (see
/// [`Matching`]). Its settings are in Preferences ▸ Library ▸ Next.
#[derive(Debug, Default)]
pub struct SuggestPanel {
    /// Whether the list shows the matches.
    pub open: bool,
    pub matching: Matching,
}
