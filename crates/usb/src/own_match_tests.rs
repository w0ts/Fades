use super::*;
use crate::manifest::{AUDIO_FIELD, HASH_FIELD, SOURCE_FIELD};
use fades_library::storage::hash_text;

const ALPHA: [u32; 4] = [1, 2, 3, 4];
const BETA: [u32; 4] = [5, 6, 7, 8];

/// Files known by path: their size and content hash; counts what is read.
#[derive(Default)]
struct Fake {
    files: HashMap<String, (u64, [u32; 4])>,
    on_key: HashMap<String, u64>,
    hashed: Vec<String>,
}

impl Fake {
    fn with(mut self, path: &str, size: u64, hash: [u32; 4]) -> Self {
        self.files.insert(path.into(), (size, hash));
        self
    }
}

impl Probe for Fake {
    fn size(&mut self, path: &str) -> Option<u64> {
        self.files.get(path).map(|f| f.0)
    }
    fn hash(&mut self, path: &str) -> Option<[u32; 4]> {
        self.hashed.push(path.into());
        self.files.get(path).map(|f| f.1)
    }
    fn key_size(&mut self, device_path: &str) -> Option<u64> {
        self.on_key.get(device_path).copied()
    }
}

fn entry(source: &str, size: Option<u64>, hash: Option<[u32; 4]>) -> Entry {
    let mut e = Entry::new();
    e.insert(SOURCE_FIELD.into(), source.into());
    if let Some(size) = size {
        e.insert(AUDIO_FIELD.into(), format!("{size}:1700000000000000000"));
    }
    if let Some(hash) = hash {
        e.insert(HASH_FIELD.into(), hash_text(hash));
    }
    e
}

fn record(entries: &[(&str, Entry)]) -> Manifest {
    entries
        .iter()
        .map(|(d, e)| ((*d).to_owned(), e.clone()))
        .collect()
}

fn index(paths: &[&str], hashes: &[(&str, [u32; 4])]) -> CollectionIndex {
    CollectionIndex::new(
        paths.iter().map(|p| (*p).to_owned()),
        hashes.iter().map(|(p, h)| ((*p).to_owned(), *h)),
    )
}

const KEY: [&str; 2] = ["/Contents/A/Alpha.flac", "/Contents/B/Beta.flac"];

fn rows(m: &Manifest, i: &CollectionIndex, probe: &mut Fake) -> Option<Vec<Option<String>>> {
    own_rows(KEY, m, i, probe, MOST_BYTES_READ)
}

#[test]
fn the_same_path_matches_without_reading_anything() {
    let m = record(&[
        (
            KEY[0],
            entry("/Users/a/Music/Alpha.flac", Some(10), Some(ALPHA)),
        ),
        (KEY[1], entry("/Users/a/Music/Beta.flac", None, None)),
    ]);
    let i = index(
        &["/Users/a/Music/Alpha.flac", "/Users/a/Music/Beta.flac"],
        &[],
    );
    let mut probe = Fake::default();
    assert_eq!(
        rows(&m, &i, &mut probe),
        Some(vec![
            Some("/Users/a/Music/Alpha.flac".into()),
            Some("/Users/a/Music/Beta.flac".into()),
        ]),
        "an old record without a hash still matches by path"
    );
    assert_eq!(probe.hashed, Vec::<String>::new());
}

#[test]
fn a_stored_hash_matches_whatever_the_path() {
    let m = record(&[(KEY[0], entry(r"D:\Music\Alpha.flac", Some(10), Some(ALPHA)))]);
    let i = index(
        &["/Users/b/Tunes/Renamed.flac", "/Users/b/Tunes/Other.flac"],
        &[
            ("/Users/b/Tunes/Renamed.flac", ALPHA),
            ("/Users/b/Tunes/Other.flac", BETA),
            ("/not/in/the/collection.flac", BETA),
        ],
    );
    let mut probe = Fake::default();
    assert_eq!(
        rows(&m, &i, &mut probe),
        Some(vec![Some("/Users/b/Tunes/Renamed.flac".into()), None])
    );
    assert_eq!(probe.hashed, Vec::<String>::new(), "no file is read");
}

#[test]
fn a_file_of_the_same_name_and_size_is_confirmed_by_its_content() {
    let m = record(&[
        (KEY[0], entry(r"D:\Music\Alpha.flac", Some(10), Some(ALPHA))),
        (
            KEY[1],
            entry("/Users/a/Music/Beta.flac", Some(20), Some(BETA)),
        ),
    ]);
    let paths = [
        "/Users/b/Music/alpha.FLAC",
        "/Users/b/Old/Alpha.flac",
        "/Users/b/Music/Beta.flac",
        "/Users/b/Music/Gamma.flac",
    ];
    let i = index(&paths, &[]);
    let mut probe = Fake::default()
        // Same name, same size, same content: found.
        .with(paths[0], 10, ALPHA)
        // Same name, other size: never read.
        .with(paths[1], 11, ALPHA)
        // Same name and size, other content: refused.
        .with(paths[2], 20, ALPHA)
        .with(paths[3], 20, BETA);
    assert_eq!(
        rows(&m, &i, &mut probe),
        Some(vec![Some(paths[0].into()), None])
    );
    assert_eq!(
        probe.hashed,
        [paths[0], paths[2]],
        "only same-sized namesakes"
    );
}

#[test]
fn the_size_comes_from_the_keys_copy_when_the_record_has_none() {
    let m = record(&[(KEY[1], entry(r"D:\Beta.flac", None, Some(BETA)))]);
    let i = index(&["/m/Beta.flac"], &[]);
    let mut probe = Fake::default().with("/m/Beta.flac", 20, BETA);
    assert_eq!(rows(&m, &i, &mut probe), None, "no size, nothing read");
    assert_eq!(probe.hashed, Vec::<String>::new());
    probe.on_key.insert(KEY[1].into(), 20);
    assert_eq!(
        rows(&m, &i, &mut probe),
        Some(vec![None, Some("/m/Beta.flac".into())])
    );
}

#[test]
fn reading_stops_at_the_budget_and_the_candidate_limit() {
    let m = record(&[
        (KEY[0], entry("/x/Alpha.flac", Some(10), Some(ALPHA))),
        (KEY[1], entry("/x/Beta.flac", Some(10), Some(BETA))),
    ]);
    let i = index(&["/m/Alpha.flac", "/m/Beta.flac"], &[]);
    let mut probe = Fake::default()
        .with("/m/Alpha.flac", 10, ALPHA)
        .with("/m/Beta.flac", 10, BETA);
    let got = own_rows(KEY, &m, &i, &mut probe, 15);
    assert_eq!(got, Some(vec![Some("/m/Alpha.flac".into()), None]));
    assert_eq!(probe.hashed, ["/m/Alpha.flac"]);

    let namesakes: Vec<String> = (0..10).map(|n| format!("/m/{n}/Alpha.flac")).collect();
    let i = CollectionIndex::new(namesakes.clone(), []);
    let mut probe = Fake::default();
    for p in &namesakes {
        probe = probe.with(p, 10, BETA);
    }
    assert_eq!(own_rows(KEY, &m, &i, &mut probe, MOST_BYTES_READ), None);
    assert_eq!(probe.hashed.len(), MOST_CANDIDATES);
}

#[test]
fn no_match_leaves_the_key_a_guest() {
    let m = record(&[(KEY[0], entry("/x/Alpha.flac", Some(10), Some(ALPHA)))]);
    let mut probe = Fake::default();
    assert_eq!(rows(&m, &index(&["/m/Other.flac"], &[]), &mut probe), None);
    assert_eq!(rows(&Manifest::new(), &index(&[], &[]), &mut probe), None);
    assert_eq!(probe.hashed, Vec::<String>::new());
}

#[test]
fn names_compare_across_systems_and_unicode_forms() {
    assert_eq!(
        name_key(r"D:\Music\Kölsch.MP3").as_deref(),
        Some("kölsch.mp3")
    );
    assert_eq!(
        name_key("/Users/a/Ko\u{308}lsch.mp3"),
        name_key(r"D:\Music\Kölsch.MP3")
    );
    assert_eq!(name_key("/Music/"), None);
}
