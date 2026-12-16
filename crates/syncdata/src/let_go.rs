//! A track whose file this device put in the trash because it left a shared
//! collection on another one: its row goes, and that is not this person's
//! deletion. Nothing is written down of it, so nothing of it travels: the
//! devices that still have the track keep it, and it can come back here as
//! it was.

use fades_library::Library;

use crate::capture::{Ctx, capture};
use crate::db;
use crate::error::Result;

/// Takes the row `track` and all it is in out of the library of this device
/// (`device`, its ID), without a word to the others.
pub fn let_go(lib: &mut Library, device: &str, track: i64) -> Result<()> {
    let conn = lib.sync_connection();
    db::install(conn)?;
    let tx = conn.transaction()?;
    // An edit not written down yet would find no row later, and be taken
    // for a deletion.
    let mut ctx = Ctx::new(&tx, device)?;
    capture(&mut ctx)?;
    ctx.finish()?;
    db::set_muted(&tx, true)?;
    fades_library::sync_access::drop_track(&tx, track)?;
    db::set_muted(&tx, false)?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
#[path = "let_go_tests.rs"]
mod tests;
