//! The items selected in a list, by the clicks as in the lists of Windows (and of the .NET
//! version): a click selects the item only, with Ctrl it is added or removed, with Shift all
//! from the last one clicked are selected (with Ctrl too: added).

use std::collections::HashSet;
use std::hash::Hash;

use gpui_kit::Modifiers;

pub(crate) struct Selection<T> {
    items: HashSet<T>,
    /// The last one clicked without Shift: the other end of a range
    anchor: Option<T>,
}

impl<T> Default for Selection<T> {
    fn default() -> Self {
        Self { items: HashSet::new(), anchor: None }
    }
}

impl<T: Clone + Eq + Hash> Selection<T> {
    pub fn contains(&self, item: &T) -> bool {
        self.items.contains(item)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.items.iter()
    }

    /// The one selected, if it is the only one
    pub fn only(&self) -> Option<&T> {
        self.items.iter().next().filter(|_| self.items.len() == 1)
    }

    pub fn clear(&mut self) {
        self.set([]);
    }

    pub fn set(&mut self, items: impl IntoIterator<Item = T>) {
        self.items = items.into_iter().collect();
        self.anchor = None;
    }

    /// Those not in the list anymore are dropped
    pub fn retain(&mut self, is_in: impl Fn(&T) -> bool) {
        self.items.retain(&is_in);
        self.anchor = self.anchor.take().filter(is_in);
    }

    /// `shown`: the items as the list shows them
    pub fn click(&mut self, shown: &[T], item: &T, modifiers: Modifiers) {
        let place = |item: &T| shown.iter().position(|other| other == item);
        if modifiers.shift
            && let (Some(from), Some(to)) = (self.anchor.as_ref().and_then(place), place(item))
        {
            if !modifiers.control {
                self.items.clear();
            }
            self.items.extend(shown[from.min(to)..=from.max(to)].iter().cloned());
            return;
        }
        if !modifiers.control {
            self.items.clear();
        }
        if !self.items.remove(item) {
            self.items.insert(item.clone());
        }
        self.anchor = Some(item.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::Selection;
    use gpui_kit::Modifiers;

    const ALL: [u32; 5] = [1, 2, 3, 4, 5];

    fn selected(selection: &Selection<u32>) -> Vec<u32> {
        ALL.into_iter().filter(|item| selection.contains(item)).collect()
    }

    #[test]
    fn a_click_selects_one_only_ctrl_adds_or_removes_and_shift_selects_a_range() {
        let (none, ctrl, shift) = (Modifiers::none(), Modifiers::control(), Modifiers::shift());
        let mut s = Selection::default();
        let mut click = |item: u32, modifiers| {
            s.click(&ALL, &item, modifiers);
            selected(&s)
        };
        assert_eq!(click(2, none), [2]);
        assert_eq!(click(4, none), [4]);
        // The one selected clicked again: still selected
        assert_eq!(click(4, none), [4]);
        assert_eq!(click(1, ctrl), [1, 4]);
        assert_eq!(click(4, ctrl), [1]);
        // From the last one clicked without Shift, either way
        assert_eq!(click(5, shift), [4, 5]);
        assert_eq!(click(2, shift), [2, 3, 4]);
        assert_eq!(click(1, none), [1]);
        assert_eq!(click(4, ctrl), [1, 4]);
        assert_eq!(click(5, Modifiers { control: true, ..shift }), [1, 4, 5]);
    }

    #[test]
    fn a_range_is_of_the_items_shown_and_needs_its_other_end() {
        let shift = Modifiers::shift();
        let mut s = Selection::default();
        // Nothing clicked before: as a click
        s.click(&ALL, &3, shift);
        assert_eq!(selected(&s), [3]);
        assert_eq!(s.only(), Some(&3));
        // Those hidden (e.g. by a filter) are not in it
        s.click(&[1, 3, 5], &5, shift);
        assert_eq!(selected(&s), [3, 5]);
        assert_eq!(s.only(), None);
        // Its other end gone
        s.retain(|item| *item != 3);
        s.click(&[1, 2, 4, 5], &1, shift);
        assert_eq!(selected(&s), [1]);
        s.set([2, 4]);
        assert_eq!(selected(&s), [2, 4]);
        s.clear();
        assert!(s.is_empty());
    }
}
