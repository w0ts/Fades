//! How alike two strings are, character by character: twice the characters of
//! their matching blocks over both lengths (1.0 for two empty strings).
//!
//! Blocks are found longest first, then recursively left and right of each. In a
//! string of 200 characters or more, a character that makes up more than 1 % of
//! it is too common to anchor a block (it can still extend one).

use std::collections::HashMap;

/// 0-1 similarity of `a` and `b`.
pub fn ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    2.0 * matched(&a, &b) as f64 / total as f64
}

/// Where each character of `b` occurs, common ones left out of long strings.
fn positions(b: &[char]) -> HashMap<char, Vec<usize>> {
    let mut map: HashMap<char, Vec<usize>> = HashMap::new();
    for (i, c) in b.iter().enumerate() {
        map.entry(*c).or_default().push(i);
    }
    if b.len() >= 200 {
        let limit = b.len() / 100 + 1;
        map.retain(|_, at| at.len() <= limit);
    }
    map
}

#[derive(Clone, Copy)]
struct Span {
    a_lo: usize,
    a_hi: usize,
    b_lo: usize,
    b_hi: usize,
}

fn matched(a: &[char], b: &[char]) -> usize {
    let index = positions(b);
    let mut queue = vec![Span {
        a_lo: 0,
        a_hi: a.len(),
        b_lo: 0,
        b_hi: b.len(),
    }];
    let mut total = 0;
    while let Some(span) = queue.pop() {
        let (at_a, at_b, size) = longest(a, b, &index, span);
        if size == 0 {
            continue;
        }
        total += size;
        if span.a_lo < at_a && span.b_lo < at_b {
            queue.push(Span {
                a_hi: at_a,
                b_hi: at_b,
                ..span
            });
        }
        if at_a + size < span.a_hi && at_b + size < span.b_hi {
            queue.push(Span {
                a_lo: at_a + size,
                b_lo: at_b + size,
                ..span
            });
        }
    }
    total
}

/// The longest block common to both spans: earliest in `a`, then in `b`.
fn longest(
    a: &[char],
    b: &[char],
    index: &HashMap<char, Vec<usize>>,
    s: Span,
) -> (usize, usize, usize) {
    let (mut best_i, mut best_j, mut size) = (s.a_lo, s.b_lo, 0);
    let mut lengths: HashMap<usize, usize> = HashMap::new();
    for i in s.a_lo..s.a_hi {
        let mut next = HashMap::new();
        for &j in index.get(&a[i]).map_or(&[][..], Vec::as_slice) {
            if j < s.b_lo {
                continue;
            }
            if j >= s.b_hi {
                break;
            }
            let k = j
                .checked_sub(1)
                .and_then(|p| lengths.get(&p))
                .copied()
                .unwrap_or(0)
                + 1;
            next.insert(j, k);
            if k > size {
                (best_i, best_j, size) = (i + 1 - k, j + 1 - k, k);
            }
        }
        lengths = next;
    }
    // A block may run on over characters too common to have anchored it.
    while best_i > s.a_lo && best_j > s.b_lo && a[best_i - 1] == b[best_j - 1] {
        (best_i, best_j, size) = (best_i - 1, best_j - 1, size + 1);
    }
    while best_i + size < s.a_hi && best_j + size < s.b_hi && a[best_i + size] == b[best_j + size] {
        size += 1;
    }
    (best_i, best_j, size)
}

#[cfg(test)]
mod tests {
    use super::ratio;

    #[test]
    fn identical_and_empty() {
        assert_eq!(ratio("", ""), 1.0);
        assert_eq!(ratio("abc", "abc"), 1.0);
        assert_eq!(ratio("", "x"), 0.0);
    }

    #[test]
    fn blocks_are_counted_once() {
        assert_eq!(ratio("abcd", "bcde"), 0.75);
        // "a" then "c": order matters, unlike a word overlap.
        assert_eq!(ratio("abc", "cba"), 1.0 / 3.0);
    }
}
