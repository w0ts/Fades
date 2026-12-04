//! Every piece of interface text goes through [`tr`]: the one place a
//! translation would be looked up. The app speaks English only.

/// The interface text for `text`.
pub fn tr(text: &str) -> &str {
    text
}
