//! Notes on playlists and comments on their entries, through the whole app:
//! the notes window, the comment column and what the list shows.

use fades_library::NodeKind;

use super::{Harness, silent_wav};
use crate::columns::BrowserColumn;

#[test]
fn a_note_saves_from_its_window_and_a_comment_sticks_to_its_entry() {
    let mut h = Harness::new("playlist-notes");
    let files = [silent_wav(&h.dir, "A"), silent_wav(&h.dir, "B")];
    let ids = h.app.browser.add_files(&files);
    let (a, b) = (ids[0], ids[1]);
    let lib = h.app.browser.library().unwrap();
    let list = lib
        .create_node(None, NodeKind::Playlist, "Friday", None)
        .unwrap();
    lib.add_to_playlist(list, &[a, b, a]).unwrap();
    let smart = lib
        .create_node(None, NodeKind::Smartlist, "All", Some("$TITLE % \"\""))
        .unwrap();

    // The comment column exists in a regular playlist only.
    let wanted = vec![BrowserColumn::Title, BrowserColumn::PlaylistComment];
    h.app.browser.show_node(smart);
    assert_eq!(
        h.app.browser.shown_columns(wanted.clone()),
        [BrowserColumn::Title]
    );
    h.app.browser.show_node(list);
    assert_eq!(h.app.browser.shown_columns(wanted.clone()), wanted);

    // The notes window opens and saves what is typed.
    h.app.browser.open_notes(list);
    assert!(h.app.browser.note_window_open());
    h.frame();
    h.app.browser.type_note("Warm up first\nthen the peak");
    h.frame();
    let saved = h
        .app
        .browser
        .library()
        .unwrap()
        .playlist_note(list)
        .unwrap();
    assert_eq!(saved, "Warm up first\nthen the peak");

    // A comment on the second row of A is not on the first.
    h.app.browser.edit_comment_in_cell(2, "  play at sunrise ");
    assert_eq!(h.app.browser.comments_shown(), ["", "", "play at sunrise"]);
    assert_eq!(
        h.app.browser.comment_window_for(2),
        Some((2, "play at sunrise".into()))
    );
    assert_eq!(
        h.app.browser.comment_window_for(0),
        Some((0, String::new()))
    );

    // Searching finds the entry by its comment, while the playlist is shown.
    assert_eq!(h.app.browser.search_shown("sunrise"), [a]);
    h.app.browser.search_shown("");
    h.app.browser.show_node(smart);
    assert_eq!(h.app.browser.search_shown("sunrise"), Vec::<i64>::new());
    h.app.browser.search_shown("");

    // Moving the entry keeps its comment.
    h.app.browser.show_node(list);
    let lib = h.app.browser.library().unwrap();
    lib.move_playlist_entries(list, &[2], 0).unwrap();
    h.app.browser.show_node(list);
    assert_eq!(h.app.browser.comments_shown(), ["play at sunrise", "", ""]);
}
