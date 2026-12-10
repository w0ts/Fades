//! Asks for "Send to…" from places that cannot reach the sync manager (the
//! library tree's menu, the controller page): they leave a request here and
//! the app picks it up on its next frame, like the toasts do. The menus and
//! the frame run on the same (screen) thread, so the queue belongs to it.

use std::cell::RefCell;

/// What a person asked to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Request {
    /// The playlist with this node id in the library.
    Playlist(i64),
    /// The playlist with this node id, made for one "Share…" of tracks: it
    /// goes when the offer ends.
    Tracks(i64),
    /// The mapping table with this key (`controls::sync` item key).
    Mapping(String),
}

thread_local! {
    static QUEUE: RefCell<Vec<Request>> = const { RefCell::new(Vec::new()) };
}

/// "Send to…" was chosen on a playlist.
pub(crate) fn send_playlist(node_id: i64) {
    QUEUE.with_borrow_mut(|q| q.push(Request::Playlist(node_id)));
}

/// "Share…" was chosen on tracks: `node_id` is the playlist made for them.
pub(crate) fn send_tracks(node_id: i64) {
    QUEUE.with_borrow_mut(|q| q.push(Request::Tracks(node_id)));
}

/// "Send to…" was chosen on a mapping table.
pub(crate) fn send_mapping(key: &str) {
    QUEUE.with_borrow_mut(|q| q.push(Request::Mapping(key.to_owned())));
}

/// The requests made since the last call, oldest first.
pub(crate) fn take() -> Vec<Request> {
    QUEUE.with_borrow_mut(std::mem::take)
}
