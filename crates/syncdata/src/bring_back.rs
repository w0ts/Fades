//! Tracks deleted on this device that the person keeps on the other ones
//! come back here: deleting a track writes that it is gone, later than
//! anything the other devices say of it, so only a later word of this
//! device's brings it back.

use std::collections::BTreeSet;

use fades_library::Library;

use crate::capture::{Ctx, capture};
use crate::db;
use crate::error::Result;
use crate::project::{Effects, project_track};
use crate::record::{Kind, visible};
use crate::track_map;

/// Brings back the rows of the tracks `uids` that were deleted on this
/// device (`device`, its ID), with their tags and cues, as stand-ins until
/// their audio is here. A track that has a row is left alone. Returns how
/// many came back.
pub fn bring_back(lib: &mut Library, device: &str, uids: &BTreeSet<String>) -> Result<usize> {
    if uids.is_empty() {
        return Ok(0);
    }
    let conn = lib.sync_connection();
    db::install(conn)?;
    let tx = conn.transaction()?;
    let mut ctx = Ctx::new(&tx, device)?;
    // The deletion itself may not be written down yet.
    capture(&mut ctx)?;
    db::set_muted(&tx, true)?;
    let mut fx = Effects::default();
    for uid in uids {
        let regs = db::load(&tx, Kind::Track, uid)?;
        if regs.is_empty() || track_map::find(&tx, uid)?.is_some() {
            continue;
        }
        if !visible(&regs) {
            ctx.exists_again(Kind::Track, uid)?;
        }
        project_track(&tx, uid, &mut fx)?;
    }
    ctx.finish()?;
    db::set_muted(&tx, false)?;
    tx.commit()?;
    Ok(fx.tracks_added)
}

#[cfg(test)]
#[path = "bring_back_tests.rs"]
mod tests;
