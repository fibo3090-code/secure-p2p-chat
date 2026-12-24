//! Which names are too alike to coexist (audit SRV-15): members and channels
//! are told apart by name alone, so "аdmin" with a Cyrillic а must not be
//! free while "admin" is taken.

use unicode_normalization::UnicodeNormalization;
use unicode_security::confusable_detection::skeleton;

/// What `name` looks like (UTS #39 skeleton), case folded. Two forms, because
/// folding first loses the likeness of capitals ("I" and "l") and folding last
/// that of small letters only a lowercase name has.
fn looks(name: &str) -> [String; 2] {
    let folded: String = name.nfkc().flat_map(char::to_lowercase).collect();
    let as_written: String = name.nfkc().collect();
    [folded, as_written].map(|n| skeleton(&n).flat_map(char::to_lowercase).collect())
}

/// Whether a name in `existing` reads the same as `name`.
pub(super) fn is_taken<'a>(name: &str, existing: impl IntoIterator<Item = &'a String>) -> bool {
    let wanted = looks(name);
    existing.into_iter().any(|other| {
        let other = looks(other);
        other[0] == wanted[0] || other[1] == wanted[1]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_read_the_same_are_taken() {
        let existing = ["admin", "Ian", "Éloïse"].map(String::from);
        for name in [
            "admin",
            "ADMIN",
            "аdmin",
            "ａｄｍｉｎ",
            "adm\u{0131}n",
            "lan",
            "ÉLOÏSE",
            "E\u{301}loïse",
        ] {
            assert!(is_taken(name, &existing), "{name}");
        }
        for name in ["adrian", "administrator", "Iana", "Eloise", "боб", "山田"] {
            assert!(!is_taken(name, &existing), "{name}");
        }
    }
}
