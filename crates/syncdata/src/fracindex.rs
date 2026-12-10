//! Fractional indexes: strings that sort between any two others, so two
//! devices can reorder one list at the same time and nothing is lost.
//!
//! A key is a fraction `0.d1d2d3...` in base 62 written with the digits
//! `0-9A-Za-z` (ASCII order is digit order), never ending in a zero digit.
//! Keys compare as plain strings.

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn digit(c: u8) -> usize {
    DIGITS.iter().position(|&d| d == c).unwrap_or(0)
}

/// A key strictly between `a` and `b` (`None`: the start and the end).
/// `a` must sort before `b`; when it does not, the result is only some key
/// after `a`.
pub fn between(a: Option<&str>, b: Option<&str>) -> String {
    let a = a.unwrap_or("").as_bytes();
    let b = b.map(str::as_bytes);
    let b = b.filter(|b| a.is_empty() || a < *b);
    String::from_utf8(midpoint(a, b)).unwrap_or_default()
}

fn midpoint(a: &[u8], b: Option<&[u8]>) -> Vec<u8> {
    if let Some(b) = b {
        let mut n = 0;
        while n < b.len() && a.get(n).copied().unwrap_or(DIGITS[0]) == b[n] {
            n += 1;
        }
        if n > 0 {
            let mut out = b[..n].to_vec();
            out.extend(midpoint(a.get(n..).unwrap_or(&[]), Some(&b[n..])));
            return out;
        }
    }
    let da = a.first().map_or(0, |&c| digit(c));
    let db = b.map_or(DIGITS.len(), |b| digit(b[0]));
    if db > da + 1 {
        return vec![DIGITS[usize::midpoint(da, db)]];
    }
    match b {
        Some(b) if b.len() > 1 => vec![b[0]],
        _ => {
            let mut out = vec![DIGITS[da]];
            out.extend(midpoint(a.get(1..).unwrap_or(&[]), None));
            out
        }
    }
}

/// Orders for a list, given what each item had before (`None`: a new item).
/// The items that are already in increasing order keep their key (the
/// longest such run), every other item gets a new key between its kept
/// neighbours. The result has one key per item, strictly increasing.
pub fn assign(existing: &[Option<String>]) -> Vec<String> {
    let kept = longest_increasing(existing);
    let mut out: Vec<String> = vec![String::new(); existing.len()];
    let mut prev: Option<String> = None;
    let mut i = 0;
    while i < existing.len() {
        if kept[i] {
            let key = existing[i].clone().unwrap_or_default();
            out[i].clone_from(&key);
            prev = Some(key);
            i += 1;
            continue;
        }
        let run_end = (i..existing.len())
            .find(|&j| kept[j])
            .unwrap_or(existing.len());
        let next =
            (run_end < existing.len()).then(|| existing[run_end].clone().unwrap_or_default());
        for slot in &mut out[i..run_end] {
            let key = between(prev.as_deref(), next.as_deref());
            slot.clone_from(&key);
            prev = Some(key);
        }
        i = run_end;
    }
    out
}

/// Which items belong to a longest strictly increasing run of the keys that
/// exist.
fn longest_increasing(items: &[Option<String>]) -> Vec<bool> {
    let mut tails: Vec<usize> = Vec::new();
    let mut back: Vec<Option<usize>> = vec![None; items.len()];
    for (i, item) in items.iter().enumerate() {
        let Some(key) = item else { continue };
        let at = tails.partition_point(|&t| items[t].as_deref().unwrap_or_default() < key.as_str());
        back[i] = at.checked_sub(1).map(|p| tails[p]);
        if at == tails.len() {
            tails.push(i);
        } else {
            tails[at] = i;
        }
    }
    let mut kept = vec![false; items.len()];
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        kept[i] = true;
        cur = back[i];
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn between_is_strictly_between() {
        let mut keys = vec![between(None, None)];
        for _ in 0..200 {
            let last = keys.last().cloned();
            keys.push(between(last.as_deref(), None));
        }
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        let (lo, hi) = (keys[10].clone(), keys[11].clone());
        let mut left = lo.clone();
        for _ in 0..100 {
            let mid = between(Some(&left), Some(&hi));
            assert!(left < mid && mid < hi, "{left} {mid} {hi}");
            left = mid;
        }
        let mut right = hi.clone();
        for _ in 0..100 {
            let mid = between(Some(&lo), Some(&right));
            assert!(lo < mid && mid < right);
            right = mid;
        }
        let first = between(None, Some(&keys[0]));
        assert!(first < keys[0]);
        assert!(!first.ends_with('0'));
    }

    #[test]
    fn assign_keeps_the_longest_ordered_run() {
        let s = |t: &str| Some(t.to_owned());
        let out = assign(&[s("V"), s("A"), s("B"), None, s("C")]);
        assert_eq!(&out[1..3], ["A", "B"]);
        assert_eq!(out[4], "C");
        assert!(out.windows(2).all(|w| w[0] < w[1]), "{out:?}");
        let fresh = assign(&[None, None, None]);
        assert!(fresh.windows(2).all(|w| w[0] < w[1]));
        let dup = assign(&[s("M"), s("M")]);
        assert!(dup[0] < dup[1]);
    }
}
