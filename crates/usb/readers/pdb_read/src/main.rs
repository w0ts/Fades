//! Prints what rekordcrate reads from a key's `export.pdb`, as JSON for `check.py`.

use std::error::Error;

use rekordcrate::DeviceExport;
use rekordcrate::device::PlaylistNode;
use serde_json::{Value, json};

fn lists(
    export: &mut DeviceExport,
    nodes: Vec<PlaylistNode>,
    folders: &[String],
    out: &mut Vec<Value>,
) -> Result<(), Box<dyn Error>> {
    for node in nodes {
        match node {
            PlaylistNode::Folder(f) => {
                let inside = [folders, &[f.name]].concat();
                lists(export, f.children, &inside, out)?;
            }
            PlaylistNode::Playlist(p) => {
                let ids: Vec<u32> = export.playlist_tracks(p.id)?.iter().map(|t| t.0).collect();
                let path = [folders, &[p.name]].concat();
                out.push(json!({"path": path, "tracks": ids}));
            }
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let key = std::env::args().nth(1).ok_or("the key's folder")?;
    let mut export = DeviceExport::open(key)?;
    let tracks: Vec<Value> = export
        .tracks()?
        .into_iter()
        .map(|(id, t)| {
            json!({
                "id": id.0, "title": t.title, "artist": t.artist, "album": t.album,
                "genre": t.genre, "key": t.key, "path": t.file_path, "bpm": t.tempo,
                "rating": u8::from(t.rating), "duration_s": t.duration_secs,
                "file_bytes": t.file_size, "rate": t.sample_rate, "cover": t.artwork_path,
            })
        })
        .collect();
    let nodes = export.playlists()?;
    let mut playlists = Vec::new();
    lists(&mut export, nodes, &[], &mut playlists)?;
    println!("{}", json!({"tracks": tracks, "playlists": playlists}));
    Ok(())
}
