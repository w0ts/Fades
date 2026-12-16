//! The playlists someone else shared with this person, as the browser shows
//! them: "name (from them)" in the "Shared with me" folder, a lock while
//! they are Read only, editing as far as the access allows, and the one
//! question when they stop being
//! shared. The lock itself holds below the screen (`syncdata::share_lock`);
//! this keeps the screen from offering what would be refused.

use std::collections::{HashMap, HashSet};

use eframe::egui;
use fades_library::{Library, Node, NodeKind};
use fades_syncdata::share_answer::{self, Withdrawn};
use fades_syncdata::share_in::{self, Mark};
use fades_syncdata::share_lock::entries_editable;

use super::Browser;
use crate::i18n::tr;
use crate::modal::{self, Ask};

/// What the person answers when something stops being shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Keep,
    Delete,
}

#[derive(Debug, Default)]
pub(crate) struct Shared {
    /// The lists from someone else, by their row.
    lists: HashMap<i64, Mark>,
    /// The folder they show in.
    folders: HashSet<i64>,
    /// The names of the shared lists, without who they came from.
    names: HashMap<i64, String>,
    /// What stopped being shared and waits for an answer.
    questions: Vec<Withdrawn>,
    /// The question on show.
    ask: Option<Ask<Answer>>,
}

/// The name to show for who shared: the one they gave, else the start of
/// their ID.
fn who(host_name: &str, host: &str) -> String {
    if host_name.is_empty() {
        host.chars().take(7).collect()
    } else {
        host_name.to_owned()
    }
}

/// A shared list's name as shown.
fn shown_name(name: &str, from: &str) -> String {
    format!("{name} ({} {from})", tr("from"))
}

/// What the screen says about a shared list with this access.
fn hint_text(access: &str, from: &str) -> String {
    let what = if entries_editable(access) {
        tr("Shared by")
    } else {
        tr("Shared read only by")
    };
    format!("{what} {from}")
}

/// The question about what a host stopped sharing.
fn question_text(w: &Withdrawn) -> String {
    format!(
        "{} {} {}. {}",
        who(&w.host_name, &w.host),
        tr("no longer shares"),
        w.names.join(", "),
        tr("Keep it as your own playlist, or delete it? Audio you already received stays.")
    )
}

impl Shared {
    /// Reads the shared lists again; the question on show stays.
    pub(super) fn reload(&mut self, lib: &mut Library) {
        let conn = lib.sync_connection();
        let marks = share_in::marks(conn).unwrap_or_else(|e| {
            log::warn!("shared playlists: {e}");
            share_in::Marks::default()
        });
        self.lists = marks.lists.into_iter().map(|m| (m.node, m)).collect();
        self.folders = marks.folders.into_iter().collect();
        self.questions = share_answer::withdrawn(conn).unwrap_or_else(|e| {
            log::warn!("shared playlists: {e}");
            Vec::new()
        });
        if self.questions.is_empty() {
            self.ask = None;
        }
    }

    /// The nodes with the shared ones named after who they came from.
    pub(super) fn named(&mut self, mut nodes: Vec<Node>) -> Vec<Node> {
        self.names.clear();
        for n in &mut nodes {
            if let Some(m) = self.lists.get(&n.id) {
                self.names.insert(n.id, n.name.clone());
                n.name = shown_name(&n.name, &who(&m.host_name, &m.host));
            }
        }
        nodes
    }

    /// It cannot be moved or deleted here, and nothing is made or moved
    /// into it.
    pub(super) fn locked(&self, node: i64) -> bool {
        self.lists.contains_key(&node) || self.folders.contains(&node)
    }

    /// Its name and notes cannot be changed: only those of a playlist
    /// shared Read and write can.
    pub(super) fn words_locked(&self, node: &Node) -> bool {
        self.locked(node.id) && (node.kind != NodeKind::Playlist || self.entries_locked(node.id))
    }

    /// The name to edit: the one it has, without who it came from.
    pub(super) fn own_name<'a>(&'a self, node: &'a Node) -> &'a str {
        self.names.get(&node.id).unwrap_or(&node.name)
    }

    /// Its tracks cannot be added, removed, moved or commented on.
    pub(super) fn entries_locked(&self, node: i64) -> bool {
        self.folders.contains(&node)
            || self
                .lists
                .get(&node)
                .is_some_and(|m| !entries_editable(&m.access))
    }

    /// Whether it shows the lock sign.
    pub(super) fn lock_sign(&self, node: i64) -> bool {
        self.lists.contains_key(&node) && self.entries_locked(node)
    }

    /// What the screen says about a locked list.
    pub(super) fn hint(&self, node: i64) -> Option<String> {
        if self.folders.contains(&node) {
            return Some(tr("Playlists other people share with you").to_owned());
        }
        self.lists
            .get(&node)
            .map(|m| hint_text(&m.access, &who(&m.host_name, &m.host)))
    }
}

impl Browser {
    /// The devices playlists here came from.
    pub(crate) fn share_hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = self.shared.lists.values().map(|m| m.host.clone()).collect();
        hosts.sort();
        hosts.dedup();
        hosts
    }

    /// The first question waiting about something no longer shared.
    pub(crate) fn share_question(&self) -> Option<&Withdrawn> {
        self.shared.questions.first()
    }

    /// The lists as the browser names them, with their rows.
    #[cfg(test)]
    pub(crate) fn list_names(&self) -> Vec<(i64, String)> {
        self.nodes.iter().map(|n| (n.id, n.name.clone())).collect()
    }

    /// Shows that question, until it is answered.
    pub(crate) fn ask_about_shares(&mut self, ctx: &egui::Context) {
        let Some(question) = self.shared.questions.first().cloned() else {
            return;
        };
        let mut slot = self.shared.ask.take().or_else(|| {
            Some(
                Ask::new(tr("Shared with me"), question_text(&question))
                    .button(tr("Keep as my own"), Answer::Keep)
                    .danger(tr("Delete"), Answer::Delete),
            )
        });
        match modal::show(ctx, &mut slot) {
            Some(answer) => self.answer_share(&question.host, answer),
            // Esc is no answer: the question stays.
            None => self.shared.ask = slot,
        }
    }

    pub(crate) fn answer_share(&mut self, host: &str, answer: Answer) {
        self.change_shares(|lib| match answer {
            Answer::Keep => share_answer::keep(lib, host),
            Answer::Delete => share_answer::delete(lib, host),
        });
    }

    /// The person removed these devices: what they shared becomes their own.
    pub(crate) fn release_shares(&mut self, hosts: &[String]) {
        for host in hosts {
            self.change_shares(|lib| share_answer::release(lib, host));
        }
    }

    fn change_shares(&mut self, act: impl FnOnce(&mut Library) -> fades_syncdata::Result<()>) {
        let Some(lib) = self.library() else { return };
        let done = act(lib);
        if let Err(e) = done {
            crate::toast::error(e.to_string());
        }
        self.refresh_changed(&[]);
        // Whose the tracks are may have changed.
        self.refresh_soon();
    }

    /// Says why `node` cannot be changed, when it cannot.
    pub(super) fn say_locked(&self, node: i64) {
        if let Some(hint) = self.shared.hint(node) {
            crate::toast::error(hint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(node: i64, access: &str) -> Mark {
        Mark {
            node,
            host: "ABCDEFGH-1234".into(),
            host_name: "Ana".into(),
            access: access.into(),
            withdrawn: false,
        }
    }

    #[test]
    fn the_lock_follows_the_access() {
        let shared = Shared {
            lists: [(1, mark(1, "read")), (2, mark(2, "read_write"))].into(),
            folders: [3].into(),
            ..Shared::default()
        };
        assert!(shared.locked(1) && shared.entries_locked(1) && shared.lock_sign(1));
        assert!(shared.locked(2) && !shared.entries_locked(2) && !shared.lock_sign(2));
        assert!(shared.locked(3) && shared.entries_locked(3) && !shared.lock_sign(3));
        assert!(!shared.locked(4) && !shared.entries_locked(4));
        assert_eq!(shared.hint(1).as_deref(), Some("Shared read only by Ana"));
        assert_eq!(shared.hint(2).as_deref(), Some("Shared by Ana"));
        assert_eq!(shared.hint(4), None);
        let node = |id, kind| Node {
            id,
            parent: None,
            position: 0,
            name: "Set".into(),
            kind,
            uuid: None,
            query: None,
        };
        assert!(shared.words_locked(&node(1, NodeKind::Playlist)));
        assert!(!shared.words_locked(&node(2, NodeKind::Playlist)));
        assert!(shared.words_locked(&node(2, NodeKind::Folder)));
        assert!(shared.words_locked(&node(3, NodeKind::Folder)));
        assert!(!shared.words_locked(&node(4, NodeKind::Playlist)));
    }

    #[test]
    fn the_names_say_who_they_came_from() {
        assert_eq!(shown_name("Set", "Ana"), "Set (from Ana)");
        assert_eq!(who("", "ABCDEFGH-1234"), "ABCDEFG");
        let question = question_text(&Withdrawn {
            host: "x".into(),
            host_name: "Ana".into(),
            names: vec!["Set".into(), "Late".into()],
        });
        assert!(
            question.starts_with("Ana no longer shares Set, Late. "),
            "{question}"
        );
    }
}
