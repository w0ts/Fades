//! Retagging from online music databases: which release a track is on, how sure
//! the match is, and which of its values may fill which library field.
//!
//! The rules are pure: the network sits behind the [`lookup::Catalog`] and
//! [`spotify::SpotifyCatalog`] traits, and the HTTP itself behind
//! [`client::Transport`], so everything runs in tests without it.
//!
//! - [`text`], [`seq`]: titles and artist names folded for comparing, and how alike
//!   two of them are.
//! - [`release`], [`regions`]: ranking a release search and finding the track on a
//!   release's tracklist, with one confidence in 0-1.
//! - [`discogs`], [`lookup`]: reading the release database's answers, and the
//!   whole lookup of one track (one to four requests).
//! - [`credits`], [`labels`], [`spotify`]: the streaming catalogue's search, which
//!   tells a track from its other versions, and its label lines.
//! - [`fields`], [`sources`]: which value goes into which field, filling only empty
//!   fields, and the order of the sources per field.
//! - [`limiter`], [`client`], [`spotify_client`]: the services' clients, paced by
//!   one shared allowance, with their retries and refusals.
//! - [`run`], [`store`]: a lookup run on several threads, and its answers kept in
//!   the library so the next run carries on.

pub mod client;
pub mod credits;
pub mod discogs;
pub mod fields;
mod json;
pub mod labels;
pub mod limiter;
pub mod lookup;
pub mod regions;
pub mod release;
pub mod run;
pub mod seq;
pub mod sources;
pub mod spotify;
pub mod spotify_client;
pub mod store;
pub mod text;

#[cfg(test)]
mod parity;

use regex::Regex;

/// A pattern of this module, compiled once.
pub(crate) fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("retag patterns are valid")
}

/// The text before and after the first `sep`, or `None` without one.
pub(crate) fn partition<'a>(text: &'a str, sep: &str) -> Option<(&'a str, &'a str)> {
    text.split_once(sep)
}

/// `items` without repeats, first occurrence kept, empty ones dropped.
pub(crate) fn unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        if !item.is_empty() && !out.contains(&item) {
            out.push(item);
        }
    }
    out
}
