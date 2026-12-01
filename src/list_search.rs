//! The search of a list by the keys typed, as a list box does, but on the texts it shows now: the
//! list of the excluded programs shows an app by its name once looked up, not as it was added (its
//! AUMID). As the .NET version (SettingsPage.AddList) and the Java version (SearchedList).

use std::time::{Duration, Instant};

/// The keys typed within this time of each other are one search
const SEARCH_TIMEOUT: Duration = Duration::from_millis(1000);

#[derive(Default)]
pub(crate) struct ListSearch {
    typed: String,
    typed_at: Option<Instant>,
}

/// Whether `text` starts with `prefix`, in any case
fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    let mut text = text.chars().flat_map(char::to_lowercase);
    prefix
        .chars()
        .flat_map(char::to_lowercase)
        .all(|c| text.next() == Some(c))
}

fn same_key(a: char, b: char) -> bool {
    a.to_lowercase().eq(b.to_lowercase())
}

impl ListSearch {
    /// The search ends when the caret is moved otherwise (the arrow keys, Home..., a click) or the
    /// list loses the focus: Space then selects the caret's item, not a search with a space
    pub fn end(&mut self) {
        self.typed.clear();
        self.typed_at = None;
    }

    /// Keys typed within the time of a search: Space is then a key of the search (a name with a
    /// space), not the selection of the caret's item
    pub fn is_searching(&self, now: Instant) -> bool {
        !self.typed.is_empty()
            && self
                .typed_at
                .is_some_and(|at| now.saturating_duration_since(at) <= SEARCH_TIMEOUT)
    }

    /// A key typed (not a control character): the item to select, the next whose text starts with
    /// the keys typed (a prefix, or the last key alone if none starts with it; the same key again:
    /// its next item). From the item after the caret for a search of one key if the caret's is
    /// selected (the same key goes on), else from the caret's (e.g. the list just focused with none
    /// selected). `texts`: the items as shown.
    pub fn type_key<S: AsRef<str>>(
        &mut self,
        key: char,
        now: Instant,
        texts: &[S],
        caret: usize,
        caret_selected: bool,
    ) -> Option<usize> {
        if self.is_searching(now) {
            self.typed.push(key);
        } else {
            self.typed = key.to_string();
        }
        self.typed_at = Some(now);
        let count = texts.len();
        if count == 0 {
            return None;
        }
        let current = if caret < count { caret } else { 0 };
        let search = |prefix: &str| {
            let one_key = prefix.chars().count() == 1;
            let start = if one_key && caret_selected { current + 1 } else { current };
            (0..count)
                .map(|k| (start + k) % count)
                .find(|&i| starts_with_ignoring_case(texts[i].as_ref(), prefix))
        };
        // The same key repeated (in any case): its next item, as with a single key
        let repeated = self.typed.chars().count() > 1 && self.typed.chars().all(|c| same_key(c, key));
        let key_alone = key.to_string();
        let prefix = if repeated { key_alone.as_str() } else { self.typed.as_str() };
        match search(prefix) {
            None if prefix.chars().count() > 1 => {
                // No item starts with the keys typed: a new search from the last key
                self.typed = key_alone.clone();
                search(&key_alone)
            }
            found => found,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS: [&str; 5] = [
        "Calculator (Microsoft.WindowsCalculator_8wekyb3d8bbwe!App)",
        "C:\\Games\\game.exe",
        "Settings (windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel)",
        "Calendar",
        "Snipping Tool",
    ];

    fn ms(start: Instant, n: u64) -> Instant {
        start + Duration::from_millis(n)
    }

    #[test]
    fn a_prefix_typed_selects_its_item_by_the_text_shown() {
        let t = Instant::now();
        let mut s = ListSearch::default();
        assert_eq!(s.type_key('s', t, &ITEMS, 0, false), Some(2));
        // "sn" within a second: the same search
        assert_eq!(s.type_key('N', ms(t, 500), &ITEMS, 2, true), Some(4));
        // Later: a new search
        assert_eq!(s.type_key('c', ms(t, 2000), &ITEMS, 4, true), Some(0));
        assert_eq!(s.type_key('a', ms(t, 2100), &ITEMS, 0, true), Some(0));
        assert_eq!(s.type_key('l', ms(t, 2200), &ITEMS, 0, true), Some(0));
        assert_eq!(s.type_key('e', ms(t, 2300), &ITEMS, 0, true), Some(3));
    }

    #[test]
    fn the_same_key_again_goes_to_its_next_item() {
        let t = Instant::now();
        let mut s = ListSearch::default();
        assert_eq!(s.type_key('c', t, &ITEMS, 0, false), Some(0));
        assert_eq!(s.type_key('c', ms(t, 100), &ITEMS, 0, true), Some(1));
        assert_eq!(s.type_key('C', ms(t, 200), &ITEMS, 1, true), Some(3));
        // Around to the first
        assert_eq!(s.type_key('c', ms(t, 300), &ITEMS, 3, true), Some(0));
    }

    #[test]
    fn a_key_with_no_item_after_the_prefix_searches_the_key_alone() {
        let t = Instant::now();
        let mut s = ListSearch::default();
        assert_eq!(s.type_key('g', t, &ITEMS, 0, false), None);
        assert_eq!(s.type_key('s', ms(t, 100), &ITEMS, 0, false), Some(2));
        // "s" then "c": none starts with "sc", "c" alone from the caret
        assert_eq!(s.type_key('c', ms(t, 200), &ITEMS, 2, true), Some(3));
    }

    #[test]
    fn a_space_is_a_key_only_in_a_search_and_the_search_ends() {
        let t = Instant::now();
        let mut s = ListSearch::default();
        assert!(!s.is_searching(t));
        assert_eq!(s.type_key('s', t, &ITEMS, 0, false), Some(2));
        assert!(s.is_searching(ms(t, 1000)));
        assert!(!s.is_searching(ms(t, 1001)));
        assert_eq!(s.type_key('n', ms(t, 100), &ITEMS, 2, true), Some(4));
        assert_eq!(s.type_key('i', ms(t, 200), &ITEMS, 4, true), Some(4));
        s.end();
        assert!(!s.is_searching(ms(t, 300)));
        // A new search of one key from the next item: the caret's is selected
        assert_eq!(s.type_key('s', ms(t, 300), &ITEMS, 2, true), Some(4));
    }

    #[test]
    fn an_empty_list_or_a_caret_past_it() {
        let t = Instant::now();
        let mut s = ListSearch::default();
        let none: [&str; 0] = [];
        assert_eq!(s.type_key('a', t, &none, 0, false), None);
        assert_eq!(s.type_key('c', ms(t, 2000), &ITEMS, 99, false), Some(0));
        assert!(starts_with_ignoring_case("Ärger", "ä"));
        assert!(!starts_with_ignoring_case("a", "ab"));
    }
}
