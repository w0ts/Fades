use std::path::PathBuf;

use fades_library::Node;

use crate::addon::{ListKey, PageKey};
use crate::browser::{Page, TreeNode};

pub const SLOTS: usize = 12;

/// The favorite that opens the suggestions (Next).
pub const NEXT_SLOT: &str = "$NEXT";

pub fn defaults() -> Vec<String> {
    let mut slots = vec![
        "$PLAYLIST/tPreparation".to_owned(),
        "$HISTORY".to_owned(),
        "$COLLECTION".to_owned(),
    ];
    slots.resize(SLOTS, String::new());
    slots
}

pub fn step(current: Option<usize>, step: i32, filled: &[bool]) -> Option<usize> {
    let is_filled = |i: usize| filled.get(i).copied().unwrap_or(false);
    match (current, step.signum()) {
        (None, _) => (0..SLOTS).find(|&i| is_filled(i)),
        (Some(c), 1) => (c + 1..SLOTS).find(|&i| is_filled(i)),
        (Some(c), -1) => (0..c).rev().find(|&i| is_filled(i)),
        (Some(_), _) => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Collection,
    History,
    Recordings,
    Loops,
    /// The suggestions beside the list.
    Next,
    Node(i64),
    Archive(i64),
    Set(i64),
    Folder(PathBuf),
    /// The collection searched for this text.
    Search(String),
    External {
        library: String,
        at: Vec<usize>,
        name: String,
    },
    /// A page the pane shows in place of the track list.
    Page(Page),
    /// The Sample Sets fold of the pane.
    SampleSets,
    /// One collection, by its id: switched on or off.
    CollectionOf(String),
    /// A guest drive's tracks in the Collection list, by its volume name.
    GuestCollection(String),
    /// A computer's or a person's library pulled over Wi-Fi: its device id,
    /// and one of its lists by key (none: all its tracks).
    Remote {
        device: String,
        list: Option<String>,
    },
    /// A list of an add-on's.
    Addon(ListKey),
}

/// What a top-level item of the pane opens, for one dragged by its header.
pub fn of_item(item: TreeNode) -> Option<Target> {
    Some(match item {
        TreeNode::History => Target::History,
        TreeNode::SampleSets => Target::SampleSets,
        TreeNode::Sets => Target::Page(Page::Sets),
        TreeNode::Trash => Target::Page(Page::Trash),
        TreeNode::Tagging => Target::Page(Page::Tagging),
        TreeNode::Duplicates => Target::Page(Page::Duplicates),
        TreeNode::TrackEditor => Target::Page(Page::Editor),
        _ => return None,
    })
}

fn page_slot(page: &Page) -> String {
    match page {
        Page::Tagging => "$PAGE/TAGGING".to_owned(),
        Page::Duplicates => "$PAGE/DUPLICATES".to_owned(),
        Page::Sets => "$PAGE/SETS".to_owned(),
        Page::Trash => "$PAGE/TRASH".to_owned(),
        Page::Editor => "$PAGE/EDITOR".to_owned(),
        Page::Addon(key) => format!("$PAGE/ADDON/{}/{}", key.addon, key.page),
    }
}

fn resolve_page(rest: &str) -> Option<Page> {
    Some(match rest {
        "TAGGING" => Page::Tagging,
        "DUPLICATES" => Page::Duplicates,
        "SETS" => Page::Sets,
        "TRASH" => Page::Trash,
        "EDITOR" => Page::Editor,
        _ => {
            let (addon, page) = rest.strip_prefix("ADDON/")?.split_once('/')?;
            if addon.is_empty() || page.is_empty() {
                return None;
            }
            // USB Export is the app's own now; an earlier favorite names an add-on.
            let addon = if page == "usb-export" { "Fades" } else { addon };
            Page::Addon(PageKey {
                addon: addon.to_owned(),
                page: page.to_owned(),
            })
        }
    })
}

/// "add-on/page/list".
fn resolve_list(rest: &str) -> Option<ListKey> {
    let mut parts = rest.splitn(3, '/').map(str::to_owned);
    let (addon, page, list) = (parts.next()?, parts.next()?, parts.next()?);
    let whole = !addon.is_empty() && !page.is_empty() && !list.is_empty();
    whole.then_some(ListKey {
        page: PageKey { addon, page },
        list,
    })
}

fn resolve_remote(rest: &str) -> Option<Target> {
    let (device, list) = match rest.split_once('/') {
        Some((device, key)) => (device, Some(key.to_owned())),
        None => (rest, None),
    };
    (!device.is_empty() && list.as_deref() != Some("")).then(|| Target::Remote {
        device: device.to_owned(),
        list,
    })
}

/// The slots a prefix names by the text after it (none for an empty one).
fn named(slot: &str, prefix: &str) -> Option<String> {
    slot.strip_prefix(prefix)
        .filter(|rest| !rest.is_empty())
        .map(str::to_owned)
}

/// The names of node `id` and its folders, the top folder first.
fn node_names(nodes: &[Node], id: i64) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    let mut at = Some(id);
    while let Some(i) = at {
        let node = nodes.iter().find(|n| n.id == i)?;
        names.push(node.name.as_str());
        at = node.parent;
    }
    names.reverse();
    Some(names)
}

pub fn node_path(nodes: &[Node], id: i64) -> Option<String> {
    node_names(nodes, id).map(|names| format!("$PLAYLIST/t{}", names.join("/t")))
}

/// Node `id` as the user reads it: its folders and its name, "Folder / List".
pub fn shown_path(nodes: &[Node], id: i64) -> Option<String> {
    node_names(nodes, id).map(|names| names.join(" / "))
}

pub fn retarget(slots: &mut [String], old: &str, new: &str) {
    let inside = format!("{old}/t");
    for slot in slots.iter_mut() {
        if slot == old {
            new.clone_into(slot);
        } else if let Some(rest) = slot.strip_prefix(&inside) {
            *slot = format!("{new}/t{rest}");
        }
    }
}

pub fn encode(nodes: &[Node], target: &Target) -> Option<String> {
    Some(match target {
        Target::Collection => "$COLLECTION".to_owned(),
        Target::History => "$HISTORY".to_owned(),
        Target::Recordings => "$RECORDER".to_owned(),
        Target::Loops => "$LOOPS".to_owned(),
        Target::Next => NEXT_SLOT.to_owned(),
        Target::Node(id) => node_path(nodes, *id)?,
        Target::Archive(id) => format!("$ARCHIVE/{id}"),
        Target::Set(id) => format!("$SET/{id}"),
        Target::Folder(dir) => format!("$FOLDER/{}", dir.display()),
        Target::Search(text) => search_slot(text),
        Target::External { library, at, name } => {
            let at: Vec<String> = at.iter().map(usize::to_string).collect();
            format!("$EXTERNAL/{library}/{}/{name}", at.join("."))
        }
        Target::Page(page) => page_slot(page),
        Target::SampleSets => "$SAMPLESETS".to_owned(),
        Target::CollectionOf(id) => format!("$COLLECTION/{id}"),
        Target::GuestCollection(name) => format!("$GUEST/{name}"),
        Target::Remote { device, list: None } => format!("$REMOTE/{device}"),
        Target::Remote {
            device,
            list: Some(key),
        } => format!("$REMOTE/{device}/{key}"),
        Target::Addon(key) => {
            let PageKey { addon, page } = &key.page;
            format!("$ADDON/{addon}/{page}/{}", key.list)
        }
    })
}

/// The favorite that keeps a search of the collection.
pub fn search_slot(text: &str) -> String {
    format!("$SEARCH/{text}")
}

pub fn resolve(nodes: &[Node], slot: &str) -> Option<Target> {
    match slot {
        "$COLLECTION" => return Some(Target::Collection),
        "$HISTORY" => return Some(Target::History),
        "$RECORDER" => return Some(Target::Recordings),
        "$LOOPS" => return Some(Target::Loops),
        NEXT_SLOT => return Some(Target::Next),
        "$SAMPLESETS" => return Some(Target::SampleSets),
        _ => {}
    }
    if let Some(rest) = slot.strip_prefix("$PAGE/") {
        return resolve_page(rest).map(Target::Page);
    }
    if let Some(rest) = slot.strip_prefix("$ADDON/") {
        return resolve_list(rest).map(Target::Addon);
    }
    if let Some(rest) = slot.strip_prefix("$REMOTE/") {
        return resolve_remote(rest);
    }
    if slot.starts_with("$COLLECTION/") {
        return named(slot, "$COLLECTION/").map(Target::CollectionOf);
    }
    if slot.starts_with("$GUEST/") {
        return named(slot, "$GUEST/").map(Target::GuestCollection);
    }
    if let Some(id) = slot.strip_prefix("$ARCHIVE/") {
        return id.parse().ok().map(Target::Archive);
    }
    if let Some(id) = slot.strip_prefix("$SET/") {
        return id.parse().ok().map(Target::Set);
    }
    if let Some(text) = slot.strip_prefix("$SEARCH/") {
        return (!text.is_empty()).then(|| Target::Search(text.to_owned()));
    }
    if let Some(dir) = slot.strip_prefix("$FOLDER/") {
        return Some(Target::Folder(PathBuf::from(dir)));
    }
    if let Some(rest) = slot.strip_prefix("$EXTERNAL/") {
        let mut parts = rest.splitn(3, '/');
        let library = parts.next()?.to_owned();
        let at = parts.next()?;
        let at = if at.is_empty() {
            Vec::new()
        } else {
            at.split('.')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?
        };
        let name = parts.next()?.to_owned();
        return Some(Target::External { library, at, name });
    }
    let rest = slot.strip_prefix("$PLAYLIST/t")?;
    let mut parent = None;
    for name in rest.split("/t") {
        let node = nodes
            .iter()
            .find(|n| n.parent == parent && n.name == name)?;
        parent = Some(node.id);
    }
    parent.map(Target::Node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_library::NodeKind;

    #[test]
    fn slots_follow_a_moved_node() {
        let mut slots = defaults();
        slots[3] = "$PLAYLIST/tGigs".to_owned();
        slots[4] = "$PLAYLIST/tGigs/tPeak".to_owned();
        slots[5] = "$PLAYLIST/tGigsOld".to_owned();
        retarget(&mut slots, "$PLAYLIST/tGigs", "$PLAYLIST/t2025/tGigs");
        assert_eq!(slots[3], "$PLAYLIST/t2025/tGigs");
        assert_eq!(
            slots[4], "$PLAYLIST/t2025/tGigs/tPeak",
            "children move along"
        );
        assert_eq!(slots[5], "$PLAYLIST/tGigsOld", "not a name prefix");
    }

    #[test]
    fn encoder_steps_one_favorite_and_stops_at_the_ends() {
        let all = [true; SLOTS];
        assert_eq!(step(None, 1, &all), Some(0));
        assert_eq!(step(Some(3), 1, &all), Some(4));
        assert_eq!(step(Some(3), 4, &all), Some(4), "one slot per click");
        assert_eq!(step(Some(3), -1, &all), Some(2));
        assert_eq!(step(Some(0), -1, &all), None);
        assert_eq!(step(Some(SLOTS - 1), 1, &all), None);
    }

    #[test]
    fn encoder_skips_empty_slots() {
        let mut filled = [false; SLOTS];
        filled[1] = true;
        filled[2] = true;
        filled[7] = true;
        assert_eq!(step(None, 1, &filled), Some(1), "first filled, not slot 0");
        assert_eq!(step(Some(2), 1, &filled), Some(7));
        assert_eq!(step(Some(7), -1, &filled), Some(2));
        assert_eq!(step(Some(1), -1, &filled), None);
    }

    fn node(id: i64, parent: Option<i64>, kind: NodeKind, name: &str) -> Node {
        Node {
            id,
            parent,
            position: 0,
            kind,
            name: name.into(),
            uuid: None,
            query: None,
        }
    }

    #[test]
    fn an_add_ons_list_round_trips_whatever_its_id() {
        let key = ListKey {
            page: PageKey {
                addon: "An add-on".into(),
                page: "lists".into(),
            },
            list: "a/b c".into(),
        };
        let slot = encode(&[], &Target::Addon(key.clone())).expect("a slot");
        assert_eq!(resolve(&[], &slot), Some(Target::Addon(key)));
        assert_eq!(resolve(&[], "$ADDON/An add-on/lists/"), None);
    }

    #[test]
    fn slots_round_trip_through_their_text_form() {
        let nodes = [
            node(1, None, NodeKind::Playlist, "Preparation"),
            node(2, None, NodeKind::Folder, "Gigs"),
            node(3, Some(2), NodeKind::Smartlist, "Peak"),
        ];
        assert_eq!(
            node_path(&nodes, 3).as_deref(),
            Some("$PLAYLIST/tGigs/tPeak")
        );
        assert_eq!(
            resolve(&nodes, "$PLAYLIST/tGigs/tPeak"),
            Some(Target::Node(3))
        );
        assert_eq!(
            resolve(&nodes, "$PLAYLIST/tPreparation"),
            Some(Target::Node(1))
        );
        assert_eq!(resolve(&nodes, "$PLAYLIST/tGigs"), Some(Target::Node(2)));
        assert_eq!(resolve(&nodes, "$PLAYLIST/tMissing"), None);
        assert_eq!(shown_path(&nodes, 3).as_deref(), Some("Gigs / Peak"));
        assert_eq!(shown_path(&nodes, 1).as_deref(), Some("Preparation"));
        assert_eq!(shown_path(&nodes, 9), None);
        assert_eq!(resolve(&nodes, "$HISTORY"), Some(Target::History));
        assert_eq!(resolve(&nodes, "$RECORDER"), Some(Target::Recordings));
        assert_eq!(resolve(&nodes, ""), None);
        assert_eq!(resolve(&nodes, "$SEARCH/"), None, "no empty search");
        assert_eq!(defaults().len(), SLOTS);
        for target in [
            Target::Collection,
            Target::Loops,
            Target::Node(3),
            Target::Archive(7),
            Target::Set(4),
            Target::Folder(PathBuf::from("/Music/House")),
            Target::Search("techno $BPM ~ 128".into()),
            Target::External {
                library: "serato".into(),
                at: vec![0, 3],
                name: "Crate / Peak".into(),
            },
            Target::External {
                library: "music".into(),
                at: Vec::new(),
                name: "Music".into(),
            },
            Target::Page(Page::Tagging),
            Target::Page(Page::Duplicates),
            Target::Page(Page::Sets),
            Target::Page(Page::Trash),
            Target::Page(Page::Editor),
            Target::Page(Page::Addon(PageKey {
                addon: "Tools".into(),
                page: "stats/week".into(),
            })),
            Target::SampleSets,
            Target::CollectionOf("c-41f2".into()),
            Target::GuestCollection("USB STICK".into()),
            Target::Remote {
                device: "ab12cd".into(),
                list: None,
            },
            Target::Remote {
                device: "ab12cd".into(),
                list: Some("k/7".into()),
            },
        ] {
            let slot = encode(&nodes, &target).expect("encodes");
            assert_eq!(resolve(&nodes, &slot), Some(target), "{slot}");
        }
    }

    /// USB Export was an add-on's page before it was the app's own.
    #[test]
    fn an_earlier_favorite_on_usb_export_opens_the_apps_page() {
        for slot in [
            "$PAGE/ADDON/Earlier/usb-export",
            "$PAGE/ADDON/Fades/usb-export",
        ] {
            let Some(Target::Page(Page::Addon(key))) = resolve(&[], slot) else {
                panic!("{slot} is no page");
            };
            assert_eq!(
                (key.addon.as_str(), key.page.as_str()),
                (crate::usb_export::NAME, crate::usb_export::PAGE)
            );
        }
    }

    #[test]
    fn the_new_slots_read_their_text_and_the_old_ones_still_read() {
        let nodes = [node(1, None, NodeKind::Playlist, "Preparation")];
        // Saved by earlier versions: each still opens what it did.
        for (slot, target) in [
            ("$COLLECTION", Target::Collection),
            ("$HISTORY", Target::History),
            ("$RECORDER", Target::Recordings),
            ("$LOOPS", Target::Loops),
            (NEXT_SLOT, Target::Next),
            ("$PLAYLIST/tPreparation", Target::Node(1)),
            ("$ARCHIVE/7", Target::Archive(7)),
            ("$SET/4", Target::Set(4)),
        ] {
            assert_eq!(resolve(&nodes, slot), Some(target), "{slot}");
        }
        assert_eq!(
            resolve(&nodes, "$PAGE/TAGGING"),
            Some(Target::Page(Page::Tagging))
        );
        assert_eq!(
            resolve(&nodes, "$COLLECTION/x"),
            Some(Target::CollectionOf("x".into()))
        );
        for broken in [
            "$PAGE/",
            "$PAGE/NOPE",
            "$PAGE/ADDON/onlyaddon",
            "$PAGE/ADDON//page",
            "$COLLECTION/",
            "$GUEST/",
            "$REMOTE/",
            "$REMOTE/dev/",
        ] {
            assert_eq!(resolve(&nodes, broken), None, "{broken}");
        }
    }

    #[test]
    fn the_headers_dragged_open_what_their_rows_do() {
        assert_eq!(of_item(TreeNode::History), Some(Target::History));
        assert_eq!(of_item(TreeNode::SampleSets), Some(Target::SampleSets));
        assert_eq!(of_item(TreeNode::Sets), Some(Target::Page(Page::Sets)));
        assert_eq!(
            of_item(TreeNode::TrackEditor),
            Some(Target::Page(Page::Editor))
        );
        assert_eq!(
            of_item(TreeNode::Playlists),
            None,
            "a caption opens nothing"
        );
        assert_eq!(
            of_item(TreeNode::AddonPages),
            None,
            "each page carries its own"
        );
    }
}
