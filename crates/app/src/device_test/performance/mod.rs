//! The Performance page's models and test, kept apart from the screen.
//!
//! - **Models**: each model with its size and a status, one Download for
//!   all (the tap is the permission: nothing is fetched without it), a
//!   progress bar each, a Skip each. Downloads are verified by SHA-256.
//! - **Test**: the Test button runs the scenario grid (`device_test::matrix`):
//!   the stem bench on one backend, then decks x stem mode x keylock, one row
//!   each, filling live. The result is kept and applied as the page's tiles
//!   show (`device_test::apply`).
//!
//! The rules are pure and tested: [`flow`] (the state machine) and [`fetch`]
//! (the download, with a fake fetcher). The app wires them in
//! `app/performance.rs`; the page is `device_test::ui`, which paints with
//! [`ui`].

pub(crate) mod catalog;
pub(crate) mod fetch;
pub(crate) mod flow;
pub(crate) mod ui;
pub(crate) mod unpack;

use super::apply::chosen_quality;
use fades_capability::{Choice, StemModel};

use flow::Size;

/// The stem model choice and model the decks run uses, given the model the
/// readings picked: the picked one where the system lets the choice pick the
/// model (iOS), and the choice stays when it already gives that model.
/// Elsewhere only the long model runs, whatever is asked
/// (`fades_separate::resolve`), so that is what is used and shown.
pub fn applied(own: Choice<StemModel>, picked: Size) -> (Choice<StemModel>, Size) {
    let wanted = Choice::Manual(match picked {
        Size::Fast => StemModel::Short,
        Size::Best => StemModel::Long,
    });
    if chosen_quality(own) == catalog::quality_of(picked) {
        return (own, picked);
    }
    if chosen_quality(wanted) == catalog::quality_of(picked) {
        return (wanted, picked);
    }
    let kept = match chosen_quality(own) {
        fades_separate::Quality::Long => Size::Best,
        fades_separate::Quality::Short => Size::Fast,
    };
    (own, kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picked_model_is_used_where_a_choice_can_pick_it() {
        let fast = Choice::Manual(StemModel::Short);
        let best = Choice::Manual(StemModel::Long);
        if cfg!(target_os = "ios") {
            assert_eq!(applied(fast, Size::Fast), (fast, Size::Fast));
            assert_eq!(applied(fast, Size::Best), (best, Size::Best));
            assert_eq!(applied(best, Size::Fast), (fast, Size::Fast));
        } else {
            // Only the long model runs: that is what the decks use.
            assert_eq!(applied(fast, Size::Fast), (fast, Size::Best));
            assert_eq!(applied(fast, Size::Best), (fast, Size::Best));
        }
    }
}
