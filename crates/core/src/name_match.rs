//! Compares a typed word with a name, for "Find a file" and the search of
//! the web page.
//!
//! A name is found by its start or by a piece of it. It is also found when
//! the typed word is close to it:
//! - the typed letters are in the name in the same order, with other
//!   letters between them ("crt" finds "cart.ts");
//! - one letter is wrong, missing, extra or swapped with its neighbor
//!   ("ruter", "roiter" and "rotuer" find "router.ts").
//!
//! Exact matches come first, then names that start with the typed word,
//! then names that contain it, and the close ones last.

/// How well a typed word matches a name. A smaller value is a better match,
/// so a list sorted by it has the best matches first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NameMatch {
    /// The name is the typed word.
    Exact,
    /// The name starts with the typed word.
    Start,
    /// The name contains the typed word.
    Inside,
    /// The name is only close to the typed word. The number says how far
    /// away it is: 1 is one skipped or wrong letter.
    Close(u8),
}

/// The shortest typed word that is matched by its letters in order.
/// Two letters in order are in almost every name.
const MIN_LEN_IN_ORDER: usize = 3;

/// The shortest typed word that may have one mistake. With three letters
/// and one of them wrong, almost every name would match.
const MIN_LEN_ONE_MISTAKE: usize = 4;

/// A typed word, prepared once and then compared with many names.
pub struct TypedWord {
    lower: String,
    chars: Vec<char>,
    // Work rows of `one_mistake`, kept here so that comparing with 10,000
    // names does not ask for memory 10,000 times.
    name: Vec<char>,
    rows: [Vec<u8>; 3],
}

impl TypedWord {
    /// Prepares `typed`. Spaces around it and the case of its letters do
    /// not matter.
    pub fn new(typed: &str) -> Self {
        let lower = typed.trim().to_lowercase();
        let chars = lower.chars().collect();
        Self {
            lower,
            chars,
            name: Vec::new(),
            rows: [Vec::new(), Vec::new(), Vec::new()],
        }
    }

    /// The typed word in small letters, without the spaces around it.
    pub fn as_str(&self) -> &str {
        &self.lower
    }

    /// True when nothing was typed.
    pub fn is_empty(&self) -> bool {
        self.lower.is_empty()
    }

    /// How well the typed word matches `name_lower`, a name in small
    /// letters. `None`: it does not match at all.
    pub fn rank(&mut self, name_lower: &str) -> Option<NameMatch> {
        if self.lower.is_empty() {
            return None;
        }
        if name_lower == self.lower {
            Some(NameMatch::Exact)
        } else if name_lower.starts_with(&self.lower) {
            Some(NameMatch::Start)
        } else if name_lower.contains(&self.lower) {
            Some(NameMatch::Inside)
        } else {
            self.close(name_lower).map(NameMatch::Close)
        }
    }

    /// How far the typed word is from `name_lower` when the name does not
    /// contain it: the number of letters skipped, or 1 for one mistake.
    /// `None`: the name is not close.
    pub fn close(&mut self, name_lower: &str) -> Option<u8> {
        self.name.clear();
        self.name.extend(name_lower.chars());
        let in_order = self.skipped_in_order();
        let mistake = self.one_mistake().then_some(1);
        match (in_order, mistake) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Looks for the typed letters in `self.name` in the same order.
    /// Returns the smallest number of other letters between them. `None`:
    /// they are not all there, or more letters are skipped than typed
    /// (then the letters are spread too thin to mean this name).
    fn skipped_in_order(&self) -> Option<u8> {
        let typed = &self.chars;
        let name = &self.name;
        if typed.len() < MIN_LEN_IN_ORDER || typed.len() > name.len() {
            return None;
        }
        let mut best: Option<usize> = None;
        for start in 0..=name.len() - typed.len() {
            if name[start] != typed[0] {
                continue;
            }
            // From this start, take each next typed letter at the first
            // place it appears. That ends as early as this start allows.
            let mut next = 1;
            let mut end = start;
            for (at, letter) in name.iter().enumerate().skip(start + 1) {
                if next == typed.len() {
                    break;
                }
                if *letter == typed[next] {
                    next += 1;
                    end = at;
                }
            }
            if next < typed.len() {
                // A later start has even fewer letters left to match.
                break;
            }
            let skipped = end + 1 - start - typed.len();
            if best.is_none_or(|b| skipped < b) {
                best = Some(skipped);
            }
        }
        best.filter(|skipped| *skipped <= typed.len())
            .map(|skipped| skipped as u8)
    }

    /// True when some piece of `self.name` is the typed word with one
    /// mistake: one letter wrong, missing, extra, or swapped with its
    /// neighbor.
    ///
    /// It fills a table row by row: one row for each typed letter, one
    /// column for each letter of the name. A cell holds the smallest number
    /// of mistakes needed to match the typed letters so far against a piece
    /// of the name that ends at that column.
    fn one_mistake(&mut self) -> bool {
        let typed = &self.chars;
        let name = &self.name;
        if typed.len() < MIN_LEN_ONE_MISTAKE || name.len() + 1 < typed.len() {
            return false;
        }
        let width = name.len() + 1;
        let [two_back, one_back, row] = &mut self.rows;
        for r in [&mut *two_back, &mut *one_back, &mut *row] {
            r.clear();
            r.resize(width, 0);
        }
        // Row 0 (nothing typed yet) is all zeros: a match may begin at any
        // place in the name.
        for i in 1..=typed.len() {
            // A cell never needs to count past 2: see below.
            row[0] = i.min(2) as u8;
            let mut lowest = row[0];
            for j in 1..=name.len() {
                let same = typed[i - 1] == name[j - 1];
                let mut cell = one_back[j - 1] + u8::from(!same); // wrong letter
                cell = cell.min(one_back[j] + 1); // extra letter typed
                cell = cell.min(row[j - 1] + 1); // letter not typed
                if i > 1 && j > 1 && typed[i - 1] == name[j - 2] && typed[i - 2] == name[j - 1] {
                    cell = cell.min(two_back[j - 2] + 1); // two letters swapped
                }
                // More than one mistake is all the same here: no match.
                row[j] = cell.min(2);
                lowest = lowest.min(row[j]);
            }
            if lowest > 1 {
                return false;
            }
            std::mem::swap(two_back, one_back);
            std::mem::swap(one_back, row);
        }
        // After the last swap the finished row is `one_back`.
        one_back.iter().any(|cell| *cell <= 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank(typed: &str, name: &str) -> Option<NameMatch> {
        TypedWord::new(typed).rank(name)
    }

    #[test]
    fn exact_start_and_inside_come_before_close() {
        assert_eq!(rank("cart.ts", "cart.ts"), Some(NameMatch::Exact));
        assert_eq!(rank("cart", "cart.ts"), Some(NameMatch::Start));
        assert_eq!(rank("art", "cart.ts"), Some(NameMatch::Inside));
        assert_eq!(rank("crt", "cart.ts"), Some(NameMatch::Close(1)));
        assert!(NameMatch::Exact < NameMatch::Start);
        assert!(NameMatch::Start < NameMatch::Inside);
        assert!(NameMatch::Inside < NameMatch::Close(1));
        assert!(NameMatch::Close(1) < NameMatch::Close(2));
    }

    #[test]
    fn spaces_and_capital_letters_in_the_typed_word_do_not_matter() {
        assert_eq!(rank("  CART ", "cart.ts"), Some(NameMatch::Start));
        assert_eq!(rank("   ", "cart.ts"), None);
        assert!(TypedWord::new("  ").is_empty());
        assert_eq!(TypedWord::new(" CaRt ").as_str(), "cart");
    }

    #[test]
    fn letters_in_order_find_the_name() {
        assert_eq!(rank("crt", "cart.ts"), Some(NameMatch::Close(1)));
        assert_eq!(
            rank("usrprof", "user_profile.rs"),
            Some(NameMatch::Close(2))
        );
        // The closest place in the name counts, not the first one.
        assert_eq!(rank("abc", "a__b__c_abxc"), Some(NameMatch::Close(1)));
        // Wrong order: not found.
        assert_eq!(rank("trc", "cart.ts"), None);
        // Two letters in order are in almost every name: not enough.
        assert_eq!(rank("ct", "cart.ts"), None);
        // The letters are there, but spread over the whole name.
        assert_eq!(rank("crt", "components_registry_list.ts"), None);
    }

    #[test]
    fn one_mistake_still_finds_the_name() {
        // A missing letter.
        assert_eq!(rank("ruter", "router.ts"), Some(NameMatch::Close(1)));
        // A wrong letter.
        assert_eq!(rank("roiter", "router.ts"), Some(NameMatch::Close(1)));
        // Two letters swapped.
        assert_eq!(rank("rotuer", "router.ts"), Some(NameMatch::Close(1)));
        assert_eq!(rank("oruter", "router.ts"), Some(NameMatch::Close(1)));
        // An extra letter.
        assert_eq!(rank("routter", "router.ts"), Some(NameMatch::Close(1)));
        // The name may have more around the typed word.
        assert_eq!(rank("roiter", "app_router.ts"), Some(NameMatch::Close(1)));
        // Letters outside English.
        assert_eq!(rank("überxicht", "übersicht.md"), Some(NameMatch::Close(1)));
    }

    #[test]
    fn two_mistakes_do_not_find_the_name() {
        assert_eq!(rank("roitar", "router.ts"), None);
        assert_eq!(rank("xouterz", "router.ts"), None);
        assert_eq!(rank("zzzz", "router.ts"), None);
    }

    #[test]
    fn a_short_word_with_a_mistake_does_not_find_the_name() {
        // "cat" is "car" with one wrong letter, but three letters with one
        // mistake would match almost every name.
        assert_eq!(rank("cat", "car.rs"), None);
    }

    #[test]
    fn one_typed_word_can_be_compared_with_many_names() {
        let mut typed = TypedWord::new("ruter");
        assert_eq!(typed.rank("a_very_long_name_with_nothing.ts"), None);
        assert_eq!(typed.rank("router.ts"), Some(NameMatch::Close(1)));
        assert_eq!(typed.rank("x"), None);
        assert_eq!(typed.rank("router.ts"), Some(NameMatch::Close(1)));
    }
}
