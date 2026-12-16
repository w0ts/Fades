//! How an own device is named inside a sentence of its card.

/// The most letters of a device's name inside a sentence of its card.
const NAME_LETTERS: usize = 18;

/// A device's name, cut with an ellipsis when it is too long for a row that
/// is to stay on one line on a phone.
pub(crate) fn short_name(name: &str) -> String {
    if name.chars().count() <= NAME_LETTERS {
        return name.to_owned();
    }
    let start: String = name.chars().take(NAME_LETTERS - 1).collect();
    format!("{}…", start.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_is_cut_for_a_sentence() {
        assert_eq!(short_name("Exactly 18 letters"), "Exactly 18 letters");
        assert_eq!(
            short_name("The laptop in the back room"),
            "The laptop in the…"
        );
    }
}
