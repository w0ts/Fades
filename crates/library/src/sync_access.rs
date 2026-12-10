//! What the sync data layer (`fades-syncdata`) needs from a library: its
//! connection, to install the change journal and to read and write rows in
//! one transaction, and the NML key an entry keeps for a track.

use rusqlite::Connection;

use crate::{Library, Result, nml_io};

impl Library {
    /// The library's database connection, for `fades-syncdata`: it keeps the
    /// change journal (triggers and `sync_*` tables) in the same file and
    /// merges other devices' records in one transaction.
    pub fn sync_connection(&mut self) -> &mut Connection {
        &mut self.conn
    }
}

/// The NML primary key a playlist entry keeps for `track` (what
/// `add_to_playlist` stores in `playlist_entries.key`).
pub fn entry_key_for_track(tx: &rusqlite::Transaction<'_>, track: i64) -> Result<String> {
    nml_io::primary_key_of(tx, track)
}
