//! The order of the left pane's top-level items: one list, saved in the
//! settings, that the pane draws and the tree encoder walks.

use super::{Outside, Page, Source, TreeNode};

impl Page {
    /// The top-level item of the pane whose entry opens the page.
    pub fn item(&self) -> TreeNode {
        match self {
            Self::Tagging => TreeNode::Tagging,
            Self::Duplicates => TreeNode::Duplicates,
            Self::Sets => TreeNode::Sets,
            Self::Trash => TreeNode::Trash,
            Self::Addon(_) => TreeNode::AddonPages,
            Self::Editor => TreeNode::TrackEditor,
        }
    }
}

impl TreeNode {
    /// Every top-level item of the pane, in the order it shows them until
    /// the person moves one.
    pub const ORDER: [Self; 21] = [
        Self::Next,
        Self::Collections,
        Self::Music,
        Self::SampleSets,
        Self::Recordings,
        Self::Sets,
        Self::Overbridge,
        Self::Loops,
        Self::History,
        Self::Playlists,
        Self::Folders,
        Self::Guests,
        Self::Received,
        Self::Computers,
        Self::DjSoftware,
        Self::LibraryXml,
        Self::Tagging,
        Self::Duplicates,
        Self::AddonPages,
        Self::TrackEditor,
        Self::Trash,
    ];

    /// Whether the person may hide it (Preferences' show tick).
    pub fn hideable(self) -> bool {
        Self::ALL.contains(&self)
    }

    /// A page entry: drawn after a space when it follows another kind.
    pub fn is_page(self) -> bool {
        matches!(
            self,
            Self::Tagging | Self::Duplicates | Self::AddonPages | Self::TrackEditor | Self::Trash
        )
    }

    /// The top-level item whose row carries `source` when dragged.
    pub fn of_dragged(source: &Source) -> Option<Self> {
        Some(match source {
            Source::Collection => Self::Collections,
            Source::Recordings => Self::Recordings,
            Source::Loops => Self::Loops,
            Source::External(Outside::Music, at) if at.is_empty() => Self::Music,
            _ => return None,
        })
    }

    /// The top-level item a section caption heads, by its fold key.
    pub fn of_caption(key: &str) -> Option<Self> {
        Some(match key {
            "playlists" => Self::Playlists,
            "folders" => Self::Folders,
            "guests" => Self::Guests,
            "dj_software" => Self::DjSoftware,
            "library_xml" => Self::LibraryXml,
            "overbridge" => Self::Overbridge,
            _ => return None,
        })
    }
}

/// The saved order made whole: the saved items first as saved (an unknown
/// or repeated one dropped), then each item of `all` missing from it put
/// right after the item that comes before it in `all` (at the head when
/// none does).
pub fn ordered(saved: &[TreeNode], all: &[TreeNode]) -> Vec<TreeNode> {
    let mut out: Vec<TreeNode> = Vec::with_capacity(all.len());
    for item in saved {
        if all.contains(item) && !out.contains(item) {
            out.push(*item);
        }
    }
    for (i, item) in all.iter().enumerate() {
        if out.contains(item) {
            continue;
        }
        let at = all[..i]
            .iter()
            .rev()
            .find_map(|before| out.iter().position(|o| o == before))
            .map_or(0, |p| p + 1);
        out.insert(at, *item);
    }
    out
}

/// Where a dragged item lands: before an item or after one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place<T> {
    Before(T),
    After(T),
}

/// `order` with `item` moved to `place` (unchanged when `place` names the
/// item itself or an item not in the order).
pub fn placed<T: Copy + PartialEq>(order: &[T], item: T, place: Place<T>) -> Vec<T> {
    let (target, after) = match place {
        Place::Before(t) => (t, false),
        Place::After(t) => (t, true),
    };
    if target == item || !order.contains(&target) || !order.contains(&item) {
        return order.to_vec();
    }
    let mut out: Vec<T> = order.iter().copied().filter(|n| *n != item).collect();
    let at = out.iter().position(|n| *n == target).unwrap_or(out.len()) + usize::from(after);
    out.insert(at, item);
    out
}

/// `order` with `item` one step up or down, kept within it.
pub fn stepped(order: &[TreeNode], item: TreeNode, up: bool) -> Vec<TreeNode> {
    let mut out = order.to_vec();
    let Some(at) = out.iter().position(|n| *n == item) else {
        return out;
    };
    let to = if up {
        at.saturating_sub(1)
    } else {
        (at + 1).min(out.len() - 1)
    };
    out.swap(at, to);
    out
}

/// The drawn items, top to bottom, with the top and bottom of each.
pub type Spans = [(TreeNode, f32, f32)];

/// Where an item let go at height `y` lands: at the boundary between the
/// drawn items nearest to it. Returns the place and the boundary's height;
/// none above or below the items (what is drawn there takes its drops).
pub fn drop_place(spans: &Spans, y: f32) -> Option<(Place<TreeNode>, f32)> {
    let (first, last) = (spans.first()?, spans.last()?);
    if y < first.1 || y > last.2 {
        return None;
    }
    let mut best = (Place::After(last.0), last.2);
    for &(item, top, _) in spans {
        if (top - y).abs() < (best.1 - y).abs() {
            best = (Place::Before(item), top);
        }
    }
    Some(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use TreeNode as N;

    #[test]
    fn the_default_order_names_every_top_level_item_once() {
        for (i, item) in N::ORDER.iter().enumerate() {
            assert!(!N::ORDER[..i].contains(item), "{item:?} twice");
        }
        for item in N::ALL {
            assert!(
                N::ORDER.contains(&item) || item == N::Archive,
                "{item:?} has no place"
            );
        }
        assert_eq!(ordered(&[], &N::ORDER), N::ORDER, "nothing saved");
    }

    #[test]
    fn ordered_keeps_the_saved_order() {
        let all = [N::Next, N::Loops, N::History, N::Tagging];
        let saved = [N::Tagging, N::History, N::Next, N::Loops];
        assert_eq!(ordered(&saved, &all), saved);
    }

    #[test]
    fn ordered_drops_what_it_does_not_know_and_repeats() {
        let all = [N::Next, N::Loops, N::History];
        let saved = [N::History, N::Tagging, N::History, N::Next, N::Loops];
        assert_eq!(ordered(&saved, &all), [N::History, N::Next, N::Loops]);
    }

    #[test]
    fn an_item_missing_from_the_saved_order_takes_its_default_place() {
        let all = [N::Next, N::Collections, N::Loops, N::History, N::Tagging];
        // Loops is new (a later version): it goes after Collections, its
        // neighbour above by default, wherever Collections was moved.
        let saved = [N::History, N::Collections, N::Next, N::Tagging];
        assert_eq!(
            ordered(&saved, &all),
            [N::History, N::Collections, N::Loops, N::Next, N::Tagging]
        );
        // The first item missing goes to the head; two missing in a row
        // stay together.
        let saved = [N::History, N::Tagging];
        assert_eq!(
            ordered(&saved, &all),
            [N::Next, N::Collections, N::Loops, N::History, N::Tagging]
        );
    }

    #[test]
    fn placed_moves_an_item_before_or_after_another() {
        let order = [N::Next, N::Collections, N::Loops, N::History];
        assert_eq!(
            placed(&order, N::History, Place::Before(N::Collections)),
            [N::Next, N::History, N::Collections, N::Loops]
        );
        assert_eq!(
            placed(&order, N::Next, Place::After(N::Loops)),
            [N::Collections, N::Loops, N::Next, N::History]
        );
        assert_eq!(placed(&order, N::Loops, Place::Before(N::Loops)), order);
        assert_eq!(placed(&order, N::Loops, Place::Before(N::Tagging)), order);
    }

    #[test]
    fn stepped_moves_one_place_and_stops_at_the_ends() {
        let order = [N::Next, N::Collections, N::Loops];
        assert_eq!(
            stepped(&order, N::Loops, true),
            [N::Next, N::Loops, N::Collections]
        );
        assert_eq!(stepped(&order, N::Next, true), order);
        assert_eq!(stepped(&order, N::Loops, false), order);
        assert_eq!(stepped(&order, N::Tagging, false), order);
    }

    #[test]
    fn a_drop_lands_on_the_nearest_boundary() {
        let spans = [
            (N::Next, 0.0, 20.0),
            (N::Playlists, 20.0, 200.0),
            (N::Tagging, 200.0, 220.0),
        ];
        assert_eq!(drop_place(&spans, 4.0), Some((Place::Before(N::Next), 0.0)));
        assert_eq!(
            drop_place(&spans, 90.0),
            Some((Place::Before(N::Playlists), 20.0))
        );
        assert_eq!(
            drop_place(&spans, 150.0),
            Some((Place::Before(N::Tagging), 200.0))
        );
        assert_eq!(
            drop_place(&spans, 219.0),
            Some((Place::After(N::Tagging), 220.0))
        );
        assert_eq!(drop_place(&[], 5.0), None);
        assert_eq!(drop_place(&spans, -1.0), None, "above the items");
        assert_eq!(drop_place(&spans, 221.0), None, "below them");
    }

    #[test]
    fn the_rows_that_carry_a_source_name_their_item() {
        assert_eq!(N::of_dragged(&Source::Collection), Some(N::Collections));
        assert_eq!(N::of_dragged(&Source::Loops), Some(N::Loops));
        assert_eq!(
            N::of_dragged(&Source::External(Outside::Music, Vec::new())),
            Some(N::Music)
        );
        assert_eq!(
            N::of_dragged(&Source::External(Outside::Music, vec![0])),
            None
        );
        assert_eq!(N::of_dragged(&Source::Node(3)), None);
    }

    #[test]
    fn a_page_names_the_item_of_its_entry() {
        let key = crate::addon::PageKey {
            addon: "a".into(),
            page: "p".into(),
        };
        assert_eq!(Page::Addon(key).item(), N::AddonPages);
        assert_eq!(Page::Editor.item(), N::TrackEditor);
        assert_eq!(Page::Sets.item(), N::Sets);
        assert_eq!(Page::Trash.item(), N::Trash);
    }
}
