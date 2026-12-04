//! Rules that follow the track on the tempo-master deck instead of a typed value.

use crate::TrackRow;

use super::{Context, Kind, Query, Term, compare, keys_match};

/// The value that makes a BPM or key rule compare with the master deck.
pub const MASTER: &str = "MASTER";

/// How close a tempo counts as "around": the same window as a typed tempo.
const AROUND_BPM: f64 = 2.5;

/// What the rules that follow the master deck compare with.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Master {
    /// The tempo the master deck plays at, after pitch changes.
    pub bpm: Option<f64>,
    /// The key of the track on the master deck.
    pub key: Option<u8>,
}

impl Master {
    /// The same reference with the tempo rounded to 0.1 BPM, so a small drift
    /// (nudging, a fader resting between two values) is not a change.
    #[must_use]
    pub fn settled(self) -> Self {
        Self {
            bpm: self.bpm.map(|b| (b * 10.0).round() / 10.0),
            ..self
        }
    }
}

/// Whether a rule value names the master deck.
pub fn is_master(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case(MASTER)
}

impl Term {
    /// Whether this rule compares with the master deck.
    pub fn follows_master(&self) -> bool {
        matches!(self.attribute.kind(), Kind::Tempo | Kind::Key) && is_master(&self.value)
    }

    /// The result of a rule that follows the master deck, `None` for any
    /// other rule. Without a master deck, or without a tempo or key on
    /// either side, nothing matches.
    pub(super) fn master_matches(&self, track: &TrackRow, cx: &Context) -> Option<bool> {
        if !self.follows_master() {
            return None;
        }
        let master = cx.master;
        Some(match self.attribute.kind() {
            Kind::Tempo => match (track.bpm, master.and_then(|m| m.bpm)) {
                (Some(bpm), Some(reference)) => compare(bpm, self.op, reference, AROUND_BPM),
                _ => false,
            },
            _ => match (track.musical_key, master.and_then(|m| m.key)) {
                (Some(key), Some(reference)) => keys_match(self.op, key, reference),
                _ => false,
            },
        })
    }
}

impl Query {
    /// Whether any rule compares with the master deck, so the list changes
    /// when the master deck does.
    pub fn follows_master(&self) -> bool {
        self.any_of.iter().flatten().any(Term::follows_master)
    }
}

/// Whether a stored smartlist query follows the master deck.
pub fn query_follows_master(query: &str) -> bool {
    Query::parse(query).is_ok_and(|q| q.follows_master())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(bpm: Option<f64>, key: Option<u8>) -> TrackRow {
        TrackRow {
            bpm,
            musical_key: key,
            ..TrackRow::default()
        }
    }

    fn with(master: Option<Master>) -> Context<'static> {
        Context {
            master,
            ..Context::default()
        }
    }

    const A_MINOR: u8 = 21;
    const C_MAJOR: u8 = 0;
    const D_MAJOR: u8 = 2;

    #[test]
    fn tempo_around_the_master_deck() {
        let q = Query::parse("$BPM ~ MASTER").unwrap();
        let cx = with(Some(Master {
            bpm: Some(128.0),
            key: None,
        }));
        assert!(q.matches_in(&track(Some(130.5), None), &cx));
        assert!(q.matches_in(&track(Some(125.5), None), &cx));
        assert!(!q.matches_in(&track(Some(130.6), None), &cx));
        assert!(!q.matches_in(&track(None, None), &cx), "no tempo, no match");
        let faster = Query::parse("$BPM > MASTER").unwrap();
        assert!(faster.matches_in(&track(Some(129.0), None), &cx));
        assert!(!faster.matches_in(&track(Some(127.0), None), &cx));
    }

    #[test]
    fn key_matching_the_master_deck() {
        let cx = with(Some(Master {
            bpm: None,
            key: Some(A_MINOR),
        }));
        let q = |text: &str, key| {
            Query::parse(text)
                .unwrap()
                .matches_in(&track(None, key), &cx)
        };
        assert!(q("$KEY ~ MASTER", Some(C_MAJOR)), "relative major");
        assert!(!q("$KEY ~ MASTER", Some(D_MAJOR)));
        assert!(q("$KEY == MASTER", Some(A_MINOR)));
        assert!(q("$KEY <> MASTER", Some(C_MAJOR)));
        assert!(!q("$KEY ~ MASTER", None), "no key, no match");
    }

    #[test]
    fn without_a_master_deck_nothing_follows() {
        let any = track(Some(128.0), Some(A_MINOR));
        for text in ["$BPM ~ MASTER", "$KEY ~ MASTER", "$KEY <> MASTER"] {
            let q = Query::parse(text).unwrap();
            assert!(!q.matches_in(&any, &with(None)), "{text}");
            assert!(
                !q.matches_in(&any, &with(Some(Master::default()))),
                "{text}"
            );
        }
    }

    #[test]
    fn master_rules_mix_with_typed_ones() {
        let q = Query::parse(r#"$BPM ~ master & $GENRE % "techno""#).unwrap();
        assert!(q.follows_master(), "any case");
        let cx = with(Some(Master {
            bpm: Some(128.0),
            key: None,
        }));
        let techno = TrackRow {
            genre: "Techno".into(),
            ..track(Some(128.0), None)
        };
        assert!(q.matches_in(&techno, &cx));
        assert!(!q.matches_in(&track(Some(128.0), None), &cx));
    }

    #[test]
    fn only_tempo_and_key_rules_follow() {
        assert!(query_follows_master("$GENRE % x | $KEY ~ MASTER"));
        assert!(
            !query_follows_master(r#"$COMMENT == "MASTER""#),
            "plain text"
        );
        assert!(!query_follows_master("$BPM ~ 128"));
        assert!(!query_follows_master("not a query"));
    }

    #[test]
    fn prints_and_reads_back() {
        let text = "$BPM ~ MASTER & $KEY ~ MASTER";
        let q = Query::parse(text).unwrap();
        assert_eq!(q.to_string(), text);
        assert_eq!(Query::parse(&q.to_string()).unwrap(), q);
    }

    #[test]
    fn a_settled_tempo_ignores_small_drift() {
        let at = |bpm| {
            Master {
                bpm: Some(bpm),
                key: Some(1),
            }
            .settled()
        };
        assert_eq!(at(128.01), at(127.99));
        assert_ne!(at(128.0), at(128.2));
        assert_eq!(at(128.04).key, Some(1));
    }
}
