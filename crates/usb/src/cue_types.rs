//! The library's cue types on the players' side. The players keep cues and loops only, each
//! a hot cue (a slot A–H) or a memory cue. A cue goes on as a cue and a loop as a loop (its
//! end the start plus its length). A fade in, a fade out and a load point, types the players
//! do not have, go on as memory cues, named with their type's word when they have no name of
//! their own so the DJ still sees what they are. Read back, a memory cue named only with such
//! a word is that type again, unnamed.
//!
//! A drop and a break (Fades' own types) go on as plain cues, a hot cue in its slot or a
//! memory cue, named "Drop" or "Break" when they have no name. Read back, a cue that is not a
//! loop and is named exactly so is that type again, unnamed.
//!
//! The collection files keep the file's types: `CUE_V2` `TYPE` 1, 2 and 3 for the fades and
//! the load point, 5 (with its length) for a loop; a drop and a break go out as `TYPE` 0,
//! named with their word when they have no name.

use fades_library::CuePoint;

/// The library's cue types (`CUE_V2` `TYPE`, and Fades' own codes for a drop and a break).
pub const CUE_PLAIN: i32 = CuePoint::CUE;
pub const CUE_FADE_IN: i32 = CuePoint::FADE_IN;
pub const CUE_FADE_OUT: i32 = CuePoint::FADE_OUT;
pub const CUE_LOAD: i32 = CuePoint::LOAD;
pub const CUE_GRID: i32 = CuePoint::GRID;
pub const CUE_LOOP: i32 = CuePoint::LOOP;
pub const CUE_DROP: i32 = CuePoint::DROP;
pub const CUE_BREAK: i32 = CuePoint::BREAK;

/// The types the players have no place for, and the word that names them on the key.
const MARKER_WORDS: [(i32, &str); 3] = [
    (CUE_FADE_IN, "Fade in"),
    (CUE_FADE_OUT, "Fade out"),
    (CUE_LOAD, "Load"),
];

/// Fades' own types, plain cues on the players, and the word that names them.
const OWN_WORDS: [(i32, &str); 2] = [(CUE_DROP, "Drop"), (CUE_BREAK, "Break")];

fn word_of(words: &[(i32, &'static str)], kind: i32) -> Option<&'static str> {
    words
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, word)| *word)
}

fn kind_named(words: &[(i32, &str)], name: &str) -> Option<i32> {
    words
        .iter()
        .find(|(_, word)| *word == name)
        .map(|(k, _)| *k)
}

/// The word of `kind` when it is a type the players do not have.
pub fn marker_word(kind: i32) -> Option<&'static str> {
    word_of(&MARKER_WORDS, kind)
}

/// The word that names a cue of `kind` without a name of its own, on the key and in the
/// collection files: a marker's, a drop's or a break's.
fn type_word(kind: i32) -> Option<&'static str> {
    marker_word(kind).or_else(|| word_of(&OWN_WORDS, kind))
}

/// Whether a cue of `kind` goes on the key as a memory cue whatever its slot.
pub fn is_marker(kind: i32) -> bool {
    marker_word(kind).is_some()
}

/// The name a cue of `kind` carries on the key: its own (`name`, already cleaned), else its
/// type's word for a type the players do not have, a drop or a break.
pub fn key_name(kind: i32, name: String) -> String {
    match type_word(kind) {
        Some(word) if name.is_empty() => word.to_owned(),
        _ => name,
    }
}

/// A cue's own name, from the name it carries on the key: its type's word is no name.
pub fn library_name(kind: i32, comment: &str) -> String {
    if type_word(kind) == Some(comment) {
        String::new()
    } else {
        comment.to_owned()
    }
}

/// A cue's type and own name, from what the key holds: `memory_point` for a memory cue that
/// is not a loop, `looping` for a loop, `comment` its name there. A memory cue named with a
/// marker's word is that marker; a cue that is not a loop named "Drop" or "Break" is that type.
pub fn from_key(memory_point: bool, looping: bool, comment: &str) -> (i32, String) {
    let own = kind_named(&OWN_WORDS, comment).filter(|_| !looping);
    let marker = kind_named(&MARKER_WORDS, comment).filter(|_| memory_point);
    own.or(marker).map_or_else(
        || (CUE_PLAIN, comment.to_owned()),
        |kind| (kind, String::new()),
    )
}

/// The type the library keeps for a cue of `kind` read from the key: a loop by its length,
/// a marker, a drop or a break its own, anything else a cue.
pub fn library_kind(kind: i32, len_ms: f64) -> i32 {
    if len_ms > 0.0 {
        CUE_LOOP
    } else if type_word(kind).is_some() {
        kind
    } else {
        CUE_PLAIN
    }
}

/// The type the collection files give a cue of `kind`: a loop by its length, a type the
/// players do not have its own, anything else (a drop and a break too) a cue.
pub fn collection_kind(kind: i32, len_ms: f64) -> i32 {
    if len_ms > 0.0 {
        CUE_LOOP
    } else if is_marker(kind) {
        kind
    } else {
        CUE_PLAIN
    }
}

/// The name the collection files give a cue of `kind`: its own, else "Drop" or "Break" for
/// those types (which go out as plain cues).
pub fn collection_name(kind: i32, name: &str) -> String {
    match word_of(&OWN_WORDS, kind) {
        Some(word) if name.is_empty() => word.to_owned(),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_named_with_their_word_and_read_back_as_themselves() {
        for (kind, word) in MARKER_WORDS {
            assert_eq!(key_name(kind, String::new()), word);
            assert_eq!(key_name(kind, "Intro".into()), "Intro");
            assert_eq!(library_name(kind, word), "");
            assert_eq!(library_name(kind, "Intro"), "Intro");
            assert_eq!(from_key(true, false, word), (kind, String::new()));
            assert_eq!(
                from_key(false, false, word),
                (CUE_PLAIN, word.to_owned()),
                "a hot cue"
            );
            assert_eq!(collection_kind(kind, 0.0), kind);
            assert_eq!(library_kind(kind, 0.0), kind);
            assert_eq!(collection_name(kind, ""), "", "its type says it");
        }
        assert_eq!(key_name(CUE_PLAIN, String::new()), "");
        assert_eq!(key_name(CUE_LOOP, String::new()), "");
        assert_eq!(library_name(CUE_PLAIN, "Load"), "Load", "a cue named so");
        assert_eq!(
            from_key(true, false, "Peak"),
            (CUE_PLAIN, "Peak".to_owned())
        );
        assert_eq!(collection_kind(CUE_LOOP, 500.0), CUE_LOOP);
        assert_eq!(
            collection_kind(CUE_LOOP, 0.0),
            CUE_PLAIN,
            "a loop without length"
        );
        assert_eq!(collection_kind(CUE_GRID, 0.0), CUE_PLAIN);
        assert_eq!(collection_kind(42, 0.0), CUE_PLAIN);
        assert_eq!(library_kind(42, 0.0), CUE_PLAIN);
    }

    #[test]
    fn drops_and_breaks_are_plain_cues_named_with_their_word_and_read_back_as_themselves() {
        for (kind, word) in OWN_WORDS {
            assert!(!is_marker(kind), "a hot cue keeps its slot");
            assert_eq!(key_name(kind, String::new()), word);
            assert_eq!(key_name(kind, "Big one".into()), "Big one");
            assert_eq!(library_name(kind, word), "");
            assert_eq!(from_key(true, false, word), (kind, String::new()));
            assert_eq!(
                from_key(false, false, word),
                (kind, String::new()),
                "a hot cue"
            );
            assert_eq!(
                from_key(false, true, word),
                (CUE_PLAIN, word.to_owned()),
                "a loop stays a loop"
            );
            assert_eq!(collection_kind(kind, 0.0), CUE_PLAIN, "TYPE 0 in the files");
            assert_eq!(collection_name(kind, ""), word);
            assert_eq!(collection_name(kind, "Big one"), "Big one");
            assert_eq!(library_kind(kind, 0.0), kind, "the library keeps it");
        }
        assert_eq!(collection_name(CUE_PLAIN, ""), "");
        assert_ne!(CUE_DROP, CUE_PLAIN);
    }
}
