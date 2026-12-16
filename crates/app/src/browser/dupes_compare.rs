//! How the copies of one group of duplicates compare, cell by cell: where a
//! quality can be ranked (lossless or not, bitrate, file size) the best copy
//! is marked better and the poorest worse; where it cannot (title, artist,
//! the kind of file, length, playlists) a value unlike the others' is
//! marked different. The path is not compared: copies always differ there.

use fades_library::TrackRow;
use fades_library::duplicates::{extension, is_lossless};

/// One cell's mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    Same,
    Better,
    Worse,
    Different,
}

/// Lengths closer than this are the same length.
const SAME_LENGTH_S: f64 = 1.0;

/// The marks of each track's cells, in the table's order: title, artist,
/// format, bitrate, time, size, playlists, path. `lists` is each track's
/// playlist count.
pub(super) fn marks(tracks: &[&TrackRow], lists: &[usize]) -> Vec<[Mark; 8]> {
    let title = unlike(
        &tracks
            .iter()
            .map(|t| t.title.trim().to_lowercase())
            .collect::<Vec<_>>(),
    );
    let artist = unlike(
        &tracks
            .iter()
            .map(|t| t.artist.trim().to_lowercase())
            .collect::<Vec<_>>(),
    );
    let format = format_marks(tracks);
    let bitrate = ranked(&tracks.iter().map(|t| t.bitrate).collect::<Vec<_>>());
    let time = length_marks(tracks);
    let size = ranked(&tracks.iter().map(|t| t.filesize_kib).collect::<Vec<_>>());
    let lists = unlike(lists);
    (0..tracks.len())
        .map(|i| {
            [
                title[i],
                artist[i],
                format[i],
                bitrate[i],
                time[i],
                size[i],
                lists[i],
                Mark::Same,
            ]
        })
        .collect()
}

/// Values unlike the most common one are different; all the same, none.
/// When no value is shared, every one is different.
fn unlike<T: PartialEq>(values: &[T]) -> Vec<Mark> {
    let count = |v: &T| values.iter().filter(|w| *w == v).count();
    let most = values.iter().map(count).max().unwrap_or(0);
    values
        .iter()
        .map(|v| {
            if most == values.len() || (most > 1 && count(v) == most) {
                Mark::Same
            } else {
                Mark::Different
            }
        })
        .collect()
}

/// The highest value is better, the lowest worse; unknown values and a
/// group where all are equal are not marked.
fn ranked<T: PartialOrd + Copy>(values: &[Option<T>]) -> Vec<Mark> {
    let known: Vec<T> = values.iter().flatten().copied().collect();
    let pick = |better: bool| {
        known
            .iter()
            .copied()
            .reduce(|a, b| if (b > a) == better { b } else { a })
    };
    let (Some(high), Some(low)) = (pick(true), pick(false)) else {
        return vec![Mark::Same; values.len()];
    };
    if high <= low {
        return vec![Mark::Same; values.len()];
    }
    values
        .iter()
        .map(|v| match v {
            Some(v) if *v >= high => Mark::Better,
            Some(v) if *v <= low => Mark::Worse,
            _ => Mark::Same,
        })
        .collect()
}

/// Lossless is better than lossy; among copies alike in that, another
/// kind of file is different.
fn format_marks(tracks: &[&TrackRow]) -> Vec<Mark> {
    let lossless: Vec<Option<u8>> = tracks
        .iter()
        .map(|t| Some(u8::from(is_lossless(t))))
        .collect();
    let rank = ranked(&lossless);
    let kinds = unlike(
        &tracks
            .iter()
            .map(|t| extension(&t.path))
            .collect::<Vec<_>>(),
    );
    rank.into_iter()
        .zip(kinds)
        .map(|(r, k)| if r == Mark::Same { k } else { r })
        .collect()
}

/// A length more than a second from most of the others' is different.
fn length_marks(tracks: &[&TrackRow]) -> Vec<Mark> {
    let lengths: Vec<Option<f64>> = tracks.iter().map(|t| t.duration_s).collect();
    let near = |a: f64| {
        lengths
            .iter()
            .flatten()
            .filter(|b| (a - **b).abs() <= SAME_LENGTH_S)
            .count()
    };
    lengths
        .iter()
        .map(|l| match l {
            Some(l) if near(*l) * 2 <= lengths.len() => Mark::Different,
            _ => Mark::Same,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::Mark::{Better, Different, Same, Worse};
    use super::*;

    fn track(path: &str, bitrate: Option<u32>, kib: Option<u64>, secs: f64) -> TrackRow {
        TrackRow {
            path: path.into(),
            title: "Try Again".into(),
            artist: "Aaliyah".into(),
            bitrate,
            filesize_kib: Some(kib.unwrap_or(1000)),
            duration_s: Some(secs),
            ..TrackRow::default()
        }
    }

    #[test]
    fn the_better_copy_is_marked_better_and_the_poorer_worse() {
        let flac = track("/a.flac", Some(900_000), Some(30_000), 240.0);
        let mp3 = track("/b.mp3", Some(320_000), Some(9_000), 240.4);
        let m = marks(&[&flac, &mp3], &[2, 2]);
        assert_eq!(m[0], [Same, Same, Better, Better, Same, Better, Same, Same]);
        assert_eq!(m[1], [Same, Same, Worse, Worse, Same, Worse, Same, Same]);
    }

    #[test]
    fn what_cannot_be_ranked_is_marked_different_where_it_differs() {
        let a = track("/a.mp3", Some(320_000), Some(9_000), 240.0);
        let b = track("/b.mp3", Some(320_000), Some(9_000), 240.0);
        let mut c = track("/c.m4a", Some(320_000), Some(9_000), 251.0);
        c.title = "Try Again (Instrumental)".into();
        let m = marks(&[&a, &b, &c], &[1, 1, 3]);
        for i in 0..2 {
            assert_eq!(m[i], [Same; 8], "the two alike");
        }
        assert_eq!(
            m[2],
            [
                Different, Same, Different, Same, Different, Same, Different, Same
            ]
        );
    }

    #[test]
    fn unknown_or_equal_values_are_not_ranked() {
        assert_eq!(ranked::<i64>(&[None, Some(3)]), [Mark::Same, Mark::Same]);
        assert_eq!(ranked(&[Some(3), Some(3)]), [Mark::Same, Mark::Same]);
        assert_eq!(
            ranked(&[Some(1), Some(2), Some(3)]),
            [Mark::Worse, Mark::Same, Mark::Better]
        );
        assert_eq!(unlike(&[1, 2]), [Mark::Different, Mark::Different]);
    }
}
