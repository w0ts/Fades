//! How alike two tracks sound, from their sound vectors. The vectors of one
//! collection all lean the same way (music sounds like music, and a techno
//! collection like techno), and what they share says nothing about a pair:
//! part of it is taken off before they are compared.

/// How much of the collection's mean is taken off. Chosen on the User's
/// tracks (Fades Plus, docs/algorithm-benchmark.md): tracks of one artist and
/// of one release come clearly closer, and those of one playlist stay as
/// close; from half of it on they drift apart.
const SHARE: f64 = 0.4;

/// What a collection's sounds have in common, ready to be taken off.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Common(Vec<f64>);

/// The length of a vector that tells something: none, or a number in it that
/// is none, and it does not.
fn told(v: &[f32]) -> Option<f64> {
    let long = v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    (long.is_finite() && long > 0.0).then_some(long)
}

impl Common {
    /// Of a collection's sound vectors. One of another size than the first
    /// is left out.
    pub fn of<'a>(sounds: impl IntoIterator<Item = &'a [f32]>) -> Self {
        let mut sum: Vec<f64> = Vec::new();
        let mut count = 0.0;
        for sound in sounds {
            let Some(long) = told(sound) else { continue };
            if !sum.is_empty() && sum.len() != sound.len() {
                continue;
            }
            sum.resize(sound.len(), 0.0);
            for (total, x) in sum.iter_mut().zip(sound) {
                *total += f64::from(*x) / long;
            }
            count += 1.0;
        }
        Self(sum.into_iter().map(|x| SHARE * x / count).collect())
    }

    /// Of a collection whose sounds (each of length 1) have this mean.
    pub fn of_mean(mean: &[f32]) -> Self {
        Self(mean.iter().map(|x| SHARE * f64::from(*x)).collect())
    }

    /// What other sounds are compared with `source` through; `None` when it
    /// has no length.
    pub fn like(&self, source: &[f32]) -> Option<Like<'_>> {
        let long = told(source)?;
        // Of another model's vectors: nothing to take off.
        let common = (self.0.len() == source.len()).then_some(self.0.as_slice());
        let own: Vec<f64> = (0..source.len())
            .map(|i| f64::from(source[i]) / long - common.map_or(0.0, |c| c[i]))
            .collect();
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let common = common.unwrap_or(&[]);
        Some(Like {
            length: dot(&own, &own).sqrt(),
            own_common: dot(&own, common),
            common_common: dot(common, common),
            own,
            common,
        })
    }
}

/// One track's sound, without what its collection has in common.
#[derive(Debug)]
pub struct Like<'a> {
    own: Vec<f64>,
    length: f64,
    common: &'a [f64],
    own_common: f64,
    common_common: f64,
}

impl Like<'_> {
    /// How alike `candidate` sounds, 0 (nothing alike) to 100; `None` when it
    /// has no length or is another model's.
    pub fn score(&self, candidate: &[f32]) -> Option<f64> {
        if candidate.len() != self.own.len() {
            return None;
        }
        let long = told(candidate)?;
        let dot = |with: &[f64]| -> f64 {
            let products = with.iter().zip(candidate).map(|(a, b)| a * f64::from(*b));
            products.sum::<f64>() / long
        };
        // Both with the common part off the candidate, multiplied out.
        let alike = dot(&self.own) - self.own_common;
        let length = (1.0 - 2.0 * dot(self.common) + self.common_common).max(0.0);
        let both = self.length * length.sqrt();
        (both > 0.0).then(|| (alike / both).clamp(0.0, 1.0) * 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(common: &Common, a: &[f32], b: &[f32]) -> Option<f64> {
        common.like(a)?.score(b)
    }

    #[test]
    fn the_same_sound_is_100_and_one_with_nothing_in_common_0() {
        let none = Common::default();
        assert_eq!(score(&none, &[1.0, 0.0], &[2.0, 0.0]), Some(100.0));
        assert_eq!(score(&none, &[1.0, 0.0], &[0.0, 1.0]), Some(0.0));
        assert_eq!(score(&none, &[1.0, 0.0], &[-1.0, 0.0]), Some(0.0));
        assert_eq!(score(&none, &[0.0, 0.0], &[0.0, 1.0]), None, "no length");
        assert_eq!(score(&none, &[1.0], &[0.0, 1.0]), None, "other models'");
        assert_eq!(score(&none, &[1.0, 0.0], &[f32::NAN, 1.0]), None);
    }

    #[test]
    fn what_a_collection_has_in_common_counts_less() {
        // All lean to the first number; the second and third tell them apart.
        let sounds = [[3.0, 1.0, 0.0], [3.0, 1.1, 0.0], [3.0, 0.0, 1.0f32]];
        let common = Common::of(sounds.iter().map(<[f32; 3]>::as_slice));
        let [a, like_a, other] = sounds;
        let gap = |c: &Common| score(c, &a, &like_a).unwrap() - score(c, &a, &other).unwrap();
        assert!(gap(&common) > 1.5 * gap(&Common::default()));
        assert!((score(&common, &a, &a).unwrap() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn it_is_a_share_of_the_mean_of_the_sounds_at_one_length() {
        let broken = [f32::NAN, 1.0];
        let sounds: [&[f32]; 5] = [&[2.0, 0.0], &[0.0, 5.0], &[0.0, 0.0], &[1.0], &broken];
        let common = Common::of(sounds);
        assert_eq!(common, Common(vec![SHARE * 0.5; 2]));
        assert_eq!(common, Common::of_mean(&[0.5, 0.5]));
        assert_eq!(Common::of([]), Common::default(), "an empty collection");
    }
}
