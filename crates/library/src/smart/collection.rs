//! Rules on `COLLECTION`: a track is in a collection when it lies in one of
//! the collection's music folders. The app owns the collections and answers
//! through `Context::collections`.

use crate::TrackRow;

use super::{Attribute, Context, Op, Query, Term};

impl Term {
    /// A rule on `COLLECTION`: `is` holds for a track inside the named
    /// collection, `is not` for any other, and for every track when the
    /// collection does not exist (or the context knows no collections).
    pub(super) fn collection_matches(&self, track: &TrackRow, cx: &Context) -> bool {
        let inside = cx
            .collections
            .and_then(|c| c.holds(self.value.trim(), track))
            .unwrap_or(false);
        inside == (self.op != Op::Ne)
    }

    /// Whether this rule picks tracks of a named collection (`is`).
    fn picks_collection(&self) -> bool {
        self.attribute == Attribute::Collection && self.op != Op::Ne
    }
}

impl Query {
    /// Whether a rule picks the tracks of a named collection, whichever
    /// collections are switched on.
    pub fn picks_collection(&self) -> bool {
        self.any_of.iter().flatten().any(Term::picks_collection)
    }

    /// The collections its rules name, `is` and `is not` alike (trimmed,
    /// each once, in order): what the query needs to be answered.
    pub fn collections_named(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for term in self.any_of.iter().flatten() {
            let name = term.value.trim();
            if term.attribute == Attribute::Collection
                && !name.is_empty()
                && !out.iter().any(|n| n.eq_ignore_ascii_case(name))
            {
                out.push(name.to_owned());
            }
        }
        out
    }
}

/// Whether a stored smartlist query picks the tracks of a named collection.
pub fn query_names_collection(query: &str) -> bool {
    Query::parse(query).is_ok_and(|q| q.picks_collection())
}

/// The collections a stored smartlist query names (none for a query that
/// does not parse).
pub fn query_collections(query: &str) -> Vec<String> {
    Query::parse(query).map_or_else(|_| Vec::new(), |q| q.collections_named())
}

#[cfg(test)]
mod tests {
    use super::super::CollectionMembers;
    use super::*;

    /// Collections by name, each holding the tracks whose path starts with
    /// its folder.
    #[derive(Debug)]
    struct Folders(Vec<(&'static str, &'static str)>);

    impl CollectionMembers for Folders {
        fn holds(&self, name: &str, track: &TrackRow) -> Option<bool> {
            self.0
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, folder)| track.path.starts_with(folder))
        }
    }

    fn track(path: &str) -> TrackRow {
        TrackRow {
            path: path.into(),
            ..TrackRow::default()
        }
    }

    fn found(query: &str, folders: &Folders, path: &str) -> bool {
        let cx = Context {
            collections: Some(folders),
            ..Context::default()
        };
        Query::parse(query).unwrap().matches_in(&track(path), &cx)
    }

    fn two() -> Folders {
        Folders(vec![("Home", "/home/"), ("Gig", "/gig/")])
    }

    #[test]
    fn is_and_is_not_follow_the_folders() {
        let c = two();
        assert!(found(r#"$COLLECTION == "Gig""#, &c, "/gig/a.wav"));
        assert!(!found(r#"$COLLECTION == "Gig""#, &c, "/home/a.wav"));
        assert!(found(r#"$COLLECTION <> "Gig""#, &c, "/home/a.wav"));
        assert!(!found(r#"$COLLECTION <> "Gig""#, &c, "/gig/a.wav"));
        assert!(
            found(r#"$collection == " gig ""#, &c, "/gig/a.wav"),
            "tolerant"
        );
        assert!(found(
            r#"$COLLECTION == "Gig" & $COMMENT == """#,
            &c,
            "/gig/a.wav"
        ));
    }

    #[test]
    fn a_missing_collection_matches_nothing_for_is_and_all_for_is_not() {
        let c = two();
        assert!(!found(r#"$COLLECTION == "Gone""#, &c, "/gig/a.wav"));
        assert!(found(r#"$COLLECTION <> "Gone""#, &c, "/gig/a.wav"));
        let alone = Query::parse(r#"$COLLECTION == "Gig""#).unwrap();
        assert!(!alone.matches(&track("/gig/a.wav")), "no collections known");
        let not = Query::parse(r#"$COLLECTION <> "Gig""#).unwrap();
        assert!(not.matches(&track("/gig/a.wav")));
    }

    #[test]
    fn the_rule_round_trips_and_old_queries_are_unchanged() {
        let text = r#"$GENRE % "Techno" & $COLLECTION == "My Gig""#;
        let q = Query::parse(text).unwrap();
        assert_eq!(q.to_string(), text);
        assert_eq!(Query::parse(&q.to_string()).unwrap(), q);
        assert_eq!(Attribute::parse("collection"), Some(Attribute::Collection));
        assert_eq!(Attribute::Collection.token(), "COLLECTION");
        let old = r#"$COLOR == "Red" | $RATING >= 4"#;
        assert_eq!(Query::parse(old).unwrap().to_string(), old);
        assert!(!Query::parse(old).unwrap().picks_collection());
        assert!(query_names_collection(text));
        assert!(!query_names_collection(r#"$COLLECTION <> "Gig""#));
        assert!(!query_names_collection("not a query"));
    }

    #[test]
    fn the_collections_a_query_names_are_listed_once() {
        let text = r#"$COLLECTION == "Gig" | $COLLECTION <> " home " & $COLLECTION == "gig""#;
        assert_eq!(query_collections(text), ["Gig", "home"]);
        assert_eq!(
            query_collections(r#"$GENRE % "Techno""#),
            Vec::<String>::new()
        );
        assert_eq!(query_collections("not a query"), Vec::<String>::new());
    }

    #[test]
    fn the_choices_are_is_and_is_not() {
        let labels: Vec<_> = super::super::choices(Attribute::Collection.kind())
            .iter()
            .map(|c| (c.op, c.label))
            .collect();
        assert_eq!(labels, [(Op::Eq, "is"), (Op::Ne, "is not")]);
    }
}
