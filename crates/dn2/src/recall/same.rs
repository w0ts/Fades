// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! After a load: does the box hold what was sent? Some fields of a Digitone
//! II's image change by themselves at a load (the project's id, a sound's
//! new link to its record...): allowed field by field, never by a count of
//! bytes. The firmware's trailer is compared by what it says. For a box
//! whose layout Fades does not know, every byte counts.

use std::ops::Range;

use super::project::{Layout, Project, TRAILER_MAGIC, Trailers};

/// Drawn anew at each load.
const PROJECT_ID: Range<usize> = 24..28;
/// The firmware's mark, only in an image straight from a copy.
const SETTINGS: usize = 12_836_864;
const MARK: Range<usize> = SETTINGS + 558..SETTINGS + 574;
const KITS: usize = 11_403_776;
const KIT_LEN: usize = 10_752;
const KIT_COUNT: usize = 129;
/// A word the box's loader does not read and its saver fills from another
/// place.
const KIT_WORD: Range<usize> = 5_808..5_810;
const KIT_SOUNDS: usize = 60;
const KIT_SOUND_COUNT: usize = 16;
const POOL: usize = 12_790_788;
const POOL_COUNT: usize = 128;
const SOUND_LEN: usize = 359;
/// The words of a sound that hold the link to its record.
const LINK: [usize; 7] = [36, 44, 52, 60, 68, 76, 84];
const LINK_KIND: [u8; 2] = [0x57, 0x01];
const PATTERNS: usize = 512;
const PATTERN_LEN: usize = 89_088;
const PATTERN_COUNT: usize = 128;
/// The lock records of a stored pattern.
const LOCKS: usize = 68_148;
const LOCK_LEN: usize = 258;
const LOCK_COUNT: usize = 80;
const UNUSED: [u8; 2] = [0xff, 0xff];
/// A pattern's link to its record, in the body of an unused lock record.
const LOCK_LINK: Range<usize> = 2..16;
const LOCK_LINK_KIND: u8 = 0x57;

/// The sound that holds image byte `at`, if any: where it starts.
fn sound_at(at: usize) -> Option<usize> {
    let in_row = |base: usize, count: usize| {
        let n = at.checked_sub(base)? / SOUND_LEN;
        (n < count).then_some(base + n * SOUND_LEN)
    };
    if at >= POOL {
        return in_row(POOL, POOL_COUNT);
    }
    let kit = at.checked_sub(KITS)? / KIT_LEN;
    (kit < KIT_COUNT).then(|| in_row(KITS + kit * KIT_LEN + KIT_SOUNDS, KIT_SOUND_COUNT))?
}

fn never_compared(at: usize) -> bool {
    let kit_word = (KITS..KITS + KIT_COUNT * KIT_LEN).contains(&at)
        && KIT_WORD.contains(&((at - KITS) % KIT_LEN));
    kit_word || PROJECT_ID.contains(&at) || MARK.contains(&at)
}

/// What an unused lock record still holds of a lock it once had: the box
/// writes nothing but the record's head there and its loader skips the
/// record. A pattern's link in there counts.
fn left_over(now: &[u8], other: &[u8], at: usize) -> bool {
    let Some(p) = at
        .checked_sub(PATTERNS)
        .filter(|p| p / PATTERN_LEN < PATTERN_COUNT)
    else {
        return false;
    };
    let Some(l) = (p % PATTERN_LEN)
        .checked_sub(LOCKS)
        .filter(|l| l / LOCK_LEN < LOCK_COUNT)
    else {
        return false;
    };
    let record = at - l % LOCK_LEN;
    let unused = |i: &[u8]| i.get(record..record + 2) == Some(&UNUSED[..]);
    let link = |i: &[u8]| i.get(record + LOCK_LINK.start) == Some(&LOCK_LINK_KIND);
    unused(now)
        && unused(other)
        && !(LOCK_LINK.contains(&(at - record)) && (link(now) || link(other)))
}

/// A link the box gave to a sound that had none.
fn new_link(now: &[u8], sent: &[u8], at: usize) -> bool {
    sound_at(at).is_some_and(|s| {
        LINK.iter().any(|w| (s + w..s + w + 2).contains(&at))
            && LINK.iter().all(|w| sent[s + w..s + w + 2] == [0, 0])
            && now[s + LINK[0]..s + LINK[0] + 2] == LINK_KIND
    })
}

fn image_difference(now: &[u8], sent: &[u8], layout: Layout) -> Option<String> {
    let dn2 = layout == Layout::DigitoneII && now.len() == sent.len();
    let at: Vec<usize> = (0..now.len().max(sent.len()))
        .filter(|&i| now.get(i) != sent.get(i))
        .filter(|&i| {
            !(dn2 && (never_compared(i) || left_over(now, sent, i) || new_link(now, sent, i)))
        })
        .collect();
    Some(format!(
        "{} image bytes differ (0x{:x}..=0x{:x})",
        at.len(),
        at.first()?,
        at.last()?
    ))
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<usize> {
        self.take(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }
}

/// The trailer the Wishes firmware writes, as far as a comparison needs it.
#[derive(Debug, PartialEq)]
struct Mtrl<'a> {
    /// Each record with its head.
    records: Vec<&'a [u8]>,
    /// The firmware's own section: tag and data of each part.
    parts: Vec<(u16, &'a [u8])>,
    /// Other sections.
    others: Vec<(u16, &'a [u8])>,
}

const MTRL_HEAD: usize = 20;
const KERNEL: u16 = 1;
const WISHES: u16 = 3;
/// The sample list and its folders: a slot's address is the box's own.
const SAMPLE_PARTS: [u16; 2] = [5, 6];

fn records(section: &[u8]) -> Option<Vec<&[u8]>> {
    let mut r = Reader(section);
    let stamp = r.u16()? as usize;
    r.take(stamp)?;
    let out = (0..r.u16()?)
        .map(|_| {
            let len = u16::from_be_bytes([*r.0.get(2)?, *r.0.get(3)?]) as usize;
            r.take(12 + len)
        })
        .collect::<Option<Vec<_>>>()?;
    r.0.is_empty().then_some(out)
}

fn parts(section: &[u8]) -> Option<Vec<(u16, &[u8])>> {
    let mut r = Reader(section);
    let mut out = Vec::new();
    while !r.0.is_empty() {
        let (tag, len) = (r.u16()?, r.u32()?);
        out.push((tag, r.take(len)?));
    }
    Some(out)
}

impl<'a> Mtrl<'a> {
    /// `data` = the content of the skippable frame. `None` = another form:
    /// compared byte by byte.
    fn parse(data: &'a [u8]) -> Option<Self> {
        if data.get(..6)? != b"MTRL\x01\x00" {
            return None;
        }
        let count = u16::from_be_bytes([*data.get(6)?, *data.get(7)?]);
        let mut r = Reader(data.get(MTRL_HEAD..)?);
        let mut m = Self {
            records: Vec::new(),
            parts: Vec::new(),
            others: Vec::new(),
        };
        for _ in 0..count {
            let (number, _flags, len) = (r.u16()?, r.u16()?, r.u32()?);
            let section = r.take(len)?;
            match number {
                KERNEL => m.records = records(section)?,
                WISHES => m.parts = parts(section)?,
                n => m.others.push((n, section)),
            }
        }
        r.0.is_empty().then_some(m)
    }

    /// Everything of `sent` is in `self`. Records may have been added.
    fn difference(&self, sent: &Mtrl) -> Option<String> {
        let lost = sent
            .records
            .iter()
            .filter(|r| !self.records.contains(r))
            .count();
        let tags: Vec<u16> = sent
            .parts
            .iter()
            .filter(|p| !SAMPLE_PARTS.contains(&p.0) && !self.parts.contains(p))
            .map(|p| p.0)
            .collect();
        match (lost, tags.is_empty(), self.others == sent.others) {
            (0, true, true) => None,
            (n, _, others) => Some(format!(
                "{n} records lost, parts {tags:?} differ, other data {}",
                if others { "equal" } else { "differs" }
            )),
        }
    }
}

fn trailer_difference(now: &Project, sent: &Project) -> Option<String> {
    let (a, b) = (now.trailers(), sent.trailers());
    if a == b || b.is_empty() {
        return None;
    }
    let ours = |t: &[(u32, &[u8])]| t.len() == 1 && t[0].0 == TRAILER_MAGIC;
    if ours(&a)
        && ours(&b)
        && let (Some(a), Some(b)) = (Mtrl::parse(a[0].1), Mtrl::parse(b[0].1))
    {
        return a.difference(&b);
    }
    Some("what is behind the image differs".into())
}

/// After a load: what is not as it was sent, or `None`.
pub fn follows(now: &Project, sent: &Project, trailers: Trailers) -> Option<String> {
    let image = image_difference(now.image(), sent.image(), sent.layout());
    let trailer = (trailers == Trailers::Keep)
        .then(|| trailer_difference(now, sent))
        .flatten();
    let all: Vec<String> = [image, trailer].into_iter().flatten().collect();
    (!all.is_empty()).then(|| all.join("; "))
}

#[cfg(test)]
mod tests {
    use super::super::project::tests::image;
    use super::*;

    fn project(change: impl Fn(&mut [u8]), trailer: Option<&[u8]>) -> Project {
        let mut i = image();
        change(&mut i);
        let mut inner = Project::from_image(&i, Layout::DigitoneII)
            .unwrap()
            .inner()
            .to_vec();
        if let Some(t) = trailer {
            inner.extend(
                [
                    &TRAILER_MAGIC.to_le_bytes()[..],
                    &(t.len() as u32).to_le_bytes(),
                    t,
                ]
                .concat(),
            );
        }
        Project::from_inner(inner, Layout::DigitoneII).unwrap()
    }

    const SOUND: usize = KITS + 3 * KIT_LEN + KIT_SOUNDS + 5 * SOUND_LEN;

    fn link(image: &mut [u8], sound: usize, first: [u8; 2]) {
        image[sound + 36..sound + 38].copy_from_slice(&first);
        image[sound + 44..sound + 46].copy_from_slice(&[0xbb, 0xae]);
        image[sound + 84..sound + 86].copy_from_slice(&[0xe1, 0x96]);
    }

    #[test]
    fn only_the_named_fields_may_change_after_a_load() {
        let sent = project(|_| (), None);
        let after = |f: &dyn Fn(&mut [u8])| follows(&project(f, None), &sent, Trailers::Cut);
        assert_eq!(after(&|i| i[24..28].fill(9)), None, "the id");
        assert_eq!(after(&|i| i[KITS + 128 * KIT_LEN + 5_808] ^= 0x40), None);
        assert_eq!(after(&|i| i[MARK].fill(1)), None, "the mark");
        assert_eq!(after(&|i| link(i, SOUND, LINK_KIND)), None, "a new link");
        assert!(
            after(&|i| link(i, SOUND, [0x57, 0x02])).is_some(),
            "not a link"
        );
        assert!(after(&|i| i[SOUND + 38] ^= 1).is_some());
        for at in [23, 28, KITS + 5_807, KITS + 5_810, MARK.start - 1, MARK.end] {
            assert!(
                after(&|i| i[at] ^= 1)
                    .unwrap()
                    .starts_with("1 image bytes differ"),
                "{at:#x}"
            );
        }
    }

    #[test]
    fn what_an_unused_lock_record_still_holds_does_not_count() {
        let at = PATTERNS + 2 * PATTERN_LEN + LOCKS + 5 * LOCK_LEN;
        let record = |f: &dyn Fn(&mut [u8])| {
            project(
                |i| {
                    i[at..at + 2].fill(0xff);
                    i[at + 2..at + LOCK_LEN].fill(0);
                    f(&mut i[at..at + LOCK_LEN]);
                },
                None,
            )
        };
        let sent = record(&|_| ());
        let old = record(&|r| r[2..].fill(0x32));
        assert_eq!(follows(&old, &sent, Trailers::Cut), None);
        let linked = record(&|r| r[2..4].copy_from_slice(&[0x57, 1]));
        assert!(follows(&linked, &sent, Trailers::Cut).is_some(), "a link");
        let used = record(&|r| r[0..2].copy_from_slice(&[0x2b, 0]));
        assert!(
            follows(&used, &sent, Trailers::Cut).is_some(),
            "a lock in use"
        );
    }

    fn mtrl(stamp: &[u8], records: &[&[u8]], parts: &[(u16, &[u8])]) -> Vec<u8> {
        let mut one = [
            &(stamp.len() as u16).to_be_bytes()[..],
            stamp,
            &(records.len() as u16).to_be_bytes(),
        ]
        .concat();
        for r in records {
            one.extend([&[1, 2][..], &(r.len() as u16).to_be_bytes(), &[0; 8], r].concat());
        }
        let three: Vec<u8> = parts
            .iter()
            .flat_map(|(t, d)| [&t.to_be_bytes()[..], &(d.len() as u32).to_be_bytes(), d].concat())
            .collect();
        let section = |n: u16, d: &[u8]| {
            [
                &n.to_be_bytes()[..],
                &[0, 0],
                &(d.len() as u32).to_be_bytes(),
                d,
            ]
            .concat()
        };
        let body = [section(1, &one), section(3, &three)].concat();
        [
            b"MTRL\x01\x00\x00\x02",
            &(body.len() as u32).to_be_bytes()[..],
            &[1; 4],
            &[7; 4],
            &body,
        ]
        .concat()
    }

    #[test]
    fn a_trailer_is_compared_by_what_it_says() {
        let p = |t: &[u8]| project(|_| (), Some(t));
        let sent = p(&mtrl(
            b"old",
            &[b"filter", b"route"],
            &[(1, b"inserts"), (3, b"tuning"), (6, b"at 100")],
        ));
        let same = p(&mtrl(
            b"newer",
            &[b"route", b"filter", b"added"],
            &[(1, b"inserts"), (3, b"tuning"), (6, b"at 200")],
        ));
        assert_eq!(follows(&same, &sent, Trailers::Keep), None);
        let lost = p(&mtrl(
            b"old",
            &[b"filter"],
            &[(1, b"other!!"), (3, b"tuning")],
        ));
        assert_eq!(
            follows(&lost, &sent, Trailers::Keep).unwrap(),
            "1 records lost, parts [1] differ, other data equal"
        );
        assert_eq!(follows(&lost, &sent, Trailers::Cut), None, "none was sent");
        assert!(follows(&project(|_| (), None), &sent, Trailers::Keep).is_some());
    }

    #[test]
    fn a_damaged_trailer_is_never_read_past_its_end() {
        let whole = mtrl(b"s", &[b"record"], &[(1, b"inserts")]);
        assert!(Mtrl::parse(&whole).is_some());
        assert!((0..whole.len()).all(|n| Mtrl::parse(&whole[..n]).is_none()));
        for at in 0..whole.len() {
            let mut bad = whole.clone();
            bad[at] = 0xff;
            let _ = Mtrl::parse(&bad);
        }
    }

    #[test]
    fn another_box_s_image_counts_every_byte() {
        let one =
            |b: u8| Project::from_image(&[9, 9, 9, 9, 9, 9, 9, 9, b, 0], Layout::Unknown).unwrap();
        assert_eq!(follows(&one(1), &one(1), Trailers::Cut), None);
        assert_eq!(
            follows(&one(2), &one(1), Trailers::Cut).unwrap(),
            "1 image bytes differ (0x8..=0x8)"
        );
    }
}
