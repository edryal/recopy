use std::cell::{Cell, RefCell};

use crate::{entry::Kind, row::Item};

/// What the list is filtered by: the search text and the selected tab.
#[derive(Default)]
pub struct Filter {
    query: RefCell<String>,
    kind: Cell<Option<Kind>>,
}

impl Filter {
    pub fn set_query(&self, query: &str) {
        self.query.replace(query.to_lowercase());
    }

    pub fn set_kind(&self, kind: Option<Kind>) {
        self.kind.set(kind);
    }

    pub fn matches(&self, item: &Item) -> bool {
        self.kind.get().is_none_or(|kind| kind == item.entry.kind)
            && fuzzy_match(&self.query.borrow(), &item.search_text)
    }
}

/// Every word of the query has to be found in the text, either as written or
/// with letters left out: `ldsty` finds `load_style`. Both must be lowercase.
pub fn fuzzy_match(query: &str, text: &str) -> bool {
    query.split_whitespace().all(|term| {
        text.contains(term)
            || text
                .split_whitespace()
                .any(|word| letters_in_order(term, word))
    })
}

/// Short terms only match as written, otherwise almost everything would match.
/// The first letter has to start the word.
fn letters_in_order(term: &str, word: &str) -> bool {
    let mut term_letters = term.chars();
    let Some(first) = term_letters.next() else {
        return true;
    };

    if term.len() < 3 || !word.starts_with(first) {
        return false;
    }

    let mut word_letters = word.chars().skip(1);
    term_letters.all(|letter| word_letters.any(|w| w == letter))
}

#[cfg(test)]
mod tests {
    use super::fuzzy_match;

    #[test]
    fn empty_query_matches_everything() {
        assert!(fuzzy_match("", "anything"));
        assert!(fuzzy_match("  ", ""));
    }

    #[test]
    fn finds_exact_text() {
        assert!(fuzzy_match("cargo", "cargo install --path ."));
        assert!(fuzzy_match("install --path", "cargo install --path ."));
    }

    #[test]
    fn finds_words_in_any_order() {
        assert!(fuzzy_match("path cargo", "cargo install --path ."));
        assert!(!fuzzy_match("path npm", "cargo install --path ."));
    }

    #[test]
    fn finds_letters_left_out() {
        assert!(fuzzy_match("ldsty", "fn load_style(window)"));
        assert!(fuzzy_match("cgo inst", "cargo install"));
    }

    #[test]
    fn fuzzy_needs_the_word_start() {
        assert!(!fuzzy_match("dsty", "fn load_style(window)"));
    }

    #[test]
    fn short_terms_are_not_fuzzy() {
        assert!(!fuzzy_match("ci", "cargo install"));
        assert!(fuzzy_match("ca", "cargo install"));
    }
}
