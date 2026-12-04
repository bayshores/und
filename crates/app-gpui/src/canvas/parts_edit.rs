//! Renaming and hiding a feature right on the picture by feature (board
//! B3, the "yours" layer of the rules board).
//!
//! `Tab` selects a feature where it stands; next to its name stand
//! `Enter` "walk me through it", `R` "rename it" and `H` "hide it". `R`
//! turns the name into a typed line in the same place. The keys are a
//! pure function (`key`) that returns what the person asked for; the view
//! writes it to the store (`Store::rename_feature`, `hide_feature`) and
//! tells the state how that went (`renamed`, `refused`).
//!
//! Inside a selected feature the arrow keys step through its blocks.
//! Next to a selected block stands `Space` "move it to another feature":
//! it lifts the block, `↑` and `↓` carry it from feature to feature, and
//! `Enter` puts it there (`Store::move_function`); `Esc` puts it back.
//!
//! Everything here works on the feature's key, the function's id and the
//! ground the scene gives the feature, never on strip positions, so the
//! islands and the building need nothing of their own.

use und_core::explain::Explained;
use und_core::layout_parts::{BlockRef, PartsScene};

use crate::canvas::parts_features::FeatureWords;

/// A key of the picture by feature, as the app hands it over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Tab,
    ShiftTab,
    Enter,
    Esc,
    Space,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    Char(char),
}

/// What the person asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditChange {
    /// Walk me through this feature.
    Walk(String),
    /// Give the feature this name; `None` gives back the agent's.
    Rename { key: String, name: Option<String> },
    /// Hide the feature from the picture.
    Hide(String),
    /// Hide the last feature on the picture: refused, as the picture
    /// would be empty (`LAST_FEATURE`).
    KeepLast,
    /// The lifted block hovers over feature `to` now: the picture shows
    /// where it would stand there.
    Carry { function: String, to: String },
    /// The lifted block goes back where it stood.
    PutBack,
    /// Move the function to feature `to`.
    Move { function: String, to: String },
}

/// Why the last feature on the picture cannot be hidden.
pub const LAST_FEATURE: &str = "this is the last feature on the picture, so it can't be hidden.";

/// What a key did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Not a key of this screen now: the picture's other keys get it.
    Pass,
    /// The key changed the selection or the typed name, nothing more.
    Took,
    Change(EditChange),
}

/// The selection and the typed name, between frames.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureEdit {
    /// The key of the selected feature.
    pub selected: Option<String>,
    /// The new name while it is typed.
    pub typing: Option<String>,
    /// The store's sentence for a refused name, or why the feature could
    /// not be hidden, shown until the next key.
    pub refused: Option<String>,
    /// The map id of the selected block's function, in the selected
    /// feature.
    pub block: Option<String>,
    /// While the selected block is lifted: the key of the feature it
    /// hovers over.
    pub carry: Option<String>,
}

/// One shown feature, for `Tab`: its key, the name it shows, and the
/// functions that stand as blocks on its ground, in the order of the
/// ground.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub key: String,
    pub name: String,
    pub blocks: Vec<String>,
}

/// The features on the picture, in the order of the recipe, then any
/// other feature the scene shows.
pub fn shown(scene: &PartsScene, said: &FeatureWords) -> Vec<Shown> {
    let explained = &said.explained;
    let on_picture = |f: usize| scene.grounds.iter().any(|g| g.feature == Some(f));
    let mut places: Vec<usize> = explained
        .recipe
        .order
        .iter()
        .filter_map(|key| explained.features.iter().position(|f| &f.key == key))
        .filter(|&f| on_picture(f))
        .collect();
    for f in 0..explained.features.len() {
        if on_picture(f) && !places.contains(&f) {
            places.push(f);
        }
    }
    places
        .into_iter()
        .map(|f| Shown {
            key: explained.features[f].key.clone(),
            name: explained.features[f].name.clone(),
            blocks: scene
                .grounds
                .iter()
                .filter(|ground| ground.feature == Some(f))
                .flat_map(|ground| &ground.slabs)
                .flat_map(|slab| &slab.blocks)
                .filter_map(|block| said.functions.get(&block.node).cloned())
                .collect(),
        })
        .collect()
}

/// The block of function `id` on the ground of feature `key`.
pub fn block_of(scene: &PartsScene, said: &FeatureWords, key: &str, id: &str) -> Option<BlockRef> {
    let g = ground_of(scene, &said.explained, key)?;
    let ground = &scene.grounds[g];
    ground.slabs.iter().enumerate().find_map(|(s, slab)| {
        slab.blocks.iter().enumerate().find_map(|(b, block)| {
            (said.functions.get(&block.node).map(String::as_str) == Some(id)).then_some(BlockRef {
                ground: g,
                slab: s,
                block: b,
            })
        })
    })
}

/// `explained` with function `id` moved to feature `to`, as
/// `Store::explained` reads it after `Store::move_function`: the function
/// leaves every other feature and joins the end of `to`'s, and its file
/// with it. The picture shows this while the block is carried.
pub fn moved(explained: &Explained, id: &str, to: &str) -> Explained {
    let mut explained = explained.clone();
    let path = id.split('#').next().unwrap_or(id).to_string();
    let in_file = |other: &String| other.split('#').next() == Some(path.as_str());
    for feature in &mut explained.features {
        if feature.key == to {
            if !feature.body.functions.iter().any(|f| f == id) {
                feature.body.functions.push(id.to_string());
            }
            if let Err(at) = feature.files.binary_search(&path) {
                feature.files.insert(at, path.clone());
            }
        } else if feature.body.functions.iter().any(|f| f == id) {
            feature.body.functions.retain(|f| f != id);
            // The file stays while another of its functions is in it.
            if !feature.body.functions.iter().any(in_file) {
                feature.files.retain(|file| file != &path);
            }
        }
    }
    explained
}

/// The ground the scene gives feature `key`.
pub fn ground_of(scene: &PartsScene, explained: &Explained, key: &str) -> Option<usize> {
    let f = explained.features.iter().position(|f| f.key == key)?;
    scene.grounds.iter().position(|g| g.feature == Some(f))
}

impl FeatureEdit {
    pub fn typing(&self) -> bool {
        self.typing.is_some()
    }

    /// Selects the feature of ground `g` (a click on its name or ground).
    /// `false` when the ground is no feature's.
    pub fn select_ground(&mut self, scene: &PartsScene, explained: &Explained, g: usize) -> bool {
        let Some(f) = scene.grounds.get(g).and_then(|ground| ground.feature) else {
            return false;
        };
        let Some(feature) = explained.features.get(f) else {
            return false;
        };
        *self = FeatureEdit {
            selected: Some(feature.key.clone()),
            ..FeatureEdit::default()
        };
        true
    }

    /// Selects block `at` with its feature (a click on the block). Only
    /// the feature when the block is no function that can move.
    pub fn select_block(&mut self, scene: &PartsScene, said: &FeatureWords, at: BlockRef) -> bool {
        // A block of another scene is not one of this picture.
        let Some(node) = scene
            .grounds
            .get(at.ground)
            .and_then(|ground| ground.slabs.get(at.slab))
            .and_then(|slab| slab.blocks.get(at.block))
            .map(|block| block.node)
        else {
            return false;
        };
        if !self.select_ground(scene, &said.explained, at.ground) {
            return false;
        }
        self.block = said.functions.get(&node).cloned();
        true
    }

    pub fn carrying(&self) -> bool {
        self.carry.is_some()
    }

    /// The store kept the typed name.
    pub fn renamed(&mut self) {
        self.typing = None;
        self.refused = None;
    }

    /// The store refused the typed name: its sentence shows, and the
    /// typed line stays to be changed.
    pub fn refuse(&mut self, sentence: &str) {
        self.refused = Some(sentence.to_string());
    }

    /// Keeps the selection on a feature that is still shown, after the
    /// picture was read again.
    pub fn keep_to(&mut self, shown: &[Shown]) {
        let Some(key) = &self.selected else {
            return;
        };
        let Some(feature) = shown.iter().find(|s| &s.key == key) else {
            *self = FeatureEdit::default();
            return;
        };
        // A block that left the feature is no longer selected; a carried
        // one stands elsewhere until it is put down.
        if !self.carrying()
            && self
                .block
                .as_ref()
                .is_some_and(|id| !feature.blocks.contains(id))
        {
            self.block = None;
        }
    }
}

/// Handles one key, for the features `shown` (`shown()`).
pub fn key(edit: &mut FeatureEdit, shown: &[Shown], key: EditKey) -> Answer {
    // A refused name shows until the next key.
    edit.refused = None;
    let at = edit
        .selected
        .as_ref()
        .and_then(|key| shown.iter().position(|s| &s.key == key));
    if let Some(typed) = edit.typing.as_mut() {
        let Some(at) = at else {
            edit.typing = None;
            return Answer::Took;
        };
        return match key {
            EditKey::Char(ch) if !ch.is_control() => {
                typed.push(ch);
                Answer::Took
            }
            EditKey::Space => {
                typed.push(' ');
                Answer::Took
            }
            EditKey::Backspace => {
                typed.pop();
                Answer::Took
            }
            EditKey::Esc => {
                edit.typing = None;
                Answer::Took
            }
            EditKey::Enter => {
                let name = typed.trim();
                Answer::Change(EditChange::Rename {
                    key: shown[at].key.clone(),
                    name: (!name.is_empty()).then(|| name.to_string()),
                })
            }
            // Tab and other keys leave the typed line as it is.
            _ => Answer::Took,
        };
    }
    let count = shown.len();
    if count == 0 {
        return Answer::Pass;
    }
    if let (Some(at), Some(id), Some(over)) = (at, edit.block.clone(), edit.carry.clone()) {
        return carry_key(edit, shown, at, id, &over, key);
    }
    if let Some(at) = at {
        let blocks = &shown[at].blocks;
        let place = edit
            .block
            .as_ref()
            .and_then(|id| blocks.iter().position(|b| b == id));
        let step = match key {
            EditKey::Right | EditKey::Down => Some(1),
            EditKey::Left | EditKey::Up => Some(-1),
            _ => None,
        };
        if let Some(by) = step {
            // From the feature to its first or last block; then along
            // the blocks, stopping at either end.
            let next = match place {
                None if by > 0 => Some(0),
                None => blocks.len().checked_sub(1),
                Some(place) => place.checked_add_signed(by).filter(|&n| n < blocks.len()),
            };
            if let Some(next) = next {
                edit.block = Some(blocks[next].clone());
            }
            return Answer::Took;
        }
        if place.is_some() {
            match key {
                EditKey::Space => {
                    edit.carry = Some(shown[at].key.clone());
                    return Answer::Took;
                }
                EditKey::Esc => {
                    edit.block = None;
                    return Answer::Took;
                }
                // The feature's own keys work as with no block selected.
                EditKey::Tab
                | EditKey::ShiftTab
                | EditKey::Enter
                | EditKey::Char('r' | 'R' | 'h' | 'H') => edit.block = None,
                _ => {}
            }
        }
    }
    match (key, at) {
        (EditKey::Tab, None) => select(edit, shown, 0),
        (EditKey::Tab, Some(at)) => select(edit, shown, (at + 1) % count),
        (EditKey::ShiftTab, None) => select(edit, shown, count - 1),
        (EditKey::ShiftTab, Some(at)) => select(edit, shown, (at + count - 1) % count),
        (EditKey::Esc, Some(_)) => {
            edit.selected = None;
            Answer::Took
        }
        (EditKey::Enter, Some(at)) => Answer::Change(EditChange::Walk(shown[at].key.clone())),
        (EditKey::Char('r' | 'R'), Some(at)) => {
            edit.typing = Some(shown[at].name.to_lowercase());
            Answer::Took
        }
        // Hiding the last feature would leave an empty picture.
        (EditKey::Char('h' | 'H'), Some(_)) if count == 1 => {
            edit.refused = Some(LAST_FEATURE.to_string());
            Answer::Change(EditChange::KeepLast)
        }
        (EditKey::Char('h' | 'H'), Some(at)) => {
            let key = shown[at].key.clone();
            // The selection goes on to the next feature, or the one
            // before when it was the last.
            edit.selected = match (shown.get(at + 1), at.checked_sub(1)) {
                (Some(next), _) => Some(next.key.clone()),
                (None, Some(before)) => Some(shown[before].key.clone()),
                (None, None) => None,
            };
            Answer::Change(EditChange::Hide(key))
        }
        _ => Answer::Pass,
    }
}

fn select(edit: &mut FeatureEdit, shown: &[Shown], at: usize) -> Answer {
    edit.selected = Some(shown[at].key.clone());
    Answer::Took
}

/// A key while the block of function `id`, from feature `shown[from]`,
/// hovers over feature `over`.
fn carry_key(
    edit: &mut FeatureEdit,
    shown: &[Shown],
    from: usize,
    id: String,
    over: &str,
    key: EditKey,
) -> Answer {
    let place = shown.iter().position(|s| s.key == over).unwrap_or(from);
    let to = match key {
        EditKey::Up => place.checked_sub(1),
        EditKey::Down => Some(place + 1).filter(|&n| n < shown.len()),
        EditKey::Enter => {
            edit.carry = None;
            if place == from {
                // Put down where it stood: nothing changed.
                return Answer::Took;
            }
            edit.selected = Some(shown[place].key.clone());
            return Answer::Change(EditChange::Move {
                function: id,
                to: shown[place].key.clone(),
            });
        }
        EditKey::Esc => {
            edit.carry = None;
            return Answer::Change(EditChange::PutBack);
        }
        // Nothing else happens while the block is carried.
        _ => return Answer::Took,
    };
    match to {
        Some(to) => {
            edit.carry = Some(shown[to].key.clone());
            Answer::Change(EditChange::Carry {
                function: id,
                to: shown[to].key.clone(),
            })
        }
        // Past the first or last feature it stays where it hovers.
        None => Answer::Took,
    }
}

/// Carries the lifted block directly over feature `to` (a click on its
/// name). Returns `Answer::Change(EditChange::Carry { .. })` when `to` is
/// another shown feature than the one it already hovers over, `Answer::Took`
/// when it already hovers over `to`, or `Answer::Pass` when nothing is
/// carried or `to` is not shown.
pub fn carry_to(edit: &mut FeatureEdit, shown: &[Shown], to: &str) -> Answer {
    edit.refused = None;
    let (Some(id), Some(over)) = (edit.block.clone(), edit.carry.as_deref()) else {
        return Answer::Pass;
    };
    if !shown.iter().any(|s| s.key == to) {
        return Answer::Pass;
    }
    if over == to {
        return Answer::Took;
    }
    edit.carry = Some(to.to_string());
    Answer::Change(EditChange::Carry {
        function: id,
        to: to.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three() -> Vec<Shown> {
        ["browse", "upload", "delete"]
            .into_iter()
            .map(|key| Shown {
                key: key.to_string(),
                name: format!("{key} Scans"),
                blocks: vec![format!("a.ts#{key}One"), format!("a.ts#{key}Two")],
            })
            .collect()
    }

    #[test]
    fn tab_steps_through_the_features_and_shift_tab_goes_back() {
        let shown = three();
        let mut edit = FeatureEdit::default();
        let mut seen = Vec::new();
        for _ in 0..4 {
            assert_eq!(key(&mut edit, &shown, EditKey::Tab), Answer::Took);
            seen.push(edit.selected.clone().unwrap());
        }
        assert_eq!(seen, ["browse", "upload", "delete", "browse"]);
        key(&mut edit, &shown, EditKey::ShiftTab);
        assert_eq!(edit.selected.as_deref(), Some("delete"));
        let mut fresh = FeatureEdit::default();
        key(&mut fresh, &shown, EditKey::ShiftTab);
        assert_eq!(fresh.selected.as_deref(), Some("delete"));
    }

    #[test]
    fn with_nothing_selected_the_other_keys_pass() {
        let shown = three();
        let mut edit = FeatureEdit::default();
        for k in [
            EditKey::Enter,
            EditKey::Esc,
            EditKey::Char('r'),
            EditKey::Char('h'),
            EditKey::Char('e'),
        ] {
            assert_eq!(key(&mut edit, &shown, k), Answer::Pass, "{k:?}");
        }
        assert_eq!(edit, FeatureEdit::default());
        assert_eq!(key(&mut edit, &[], EditKey::Tab), Answer::Pass);
    }

    #[test]
    fn enter_walks_esc_clears_and_other_keys_pass() {
        let shown = three();
        let mut edit = FeatureEdit::default();
        key(&mut edit, &shown, EditKey::Tab);
        assert_eq!(
            key(&mut edit, &shown, EditKey::Enter),
            Answer::Change(EditChange::Walk("browse".to_string()))
        );
        assert_eq!(key(&mut edit, &shown, EditKey::Char('e')), Answer::Pass);
        assert_eq!(key(&mut edit, &shown, EditKey::Esc), Answer::Took);
        assert_eq!(edit.selected, None);
    }

    #[test]
    fn r_types_a_new_name_and_enter_asks_for_it() {
        let shown = three();
        let mut edit = FeatureEdit::default();
        key(&mut edit, &shown, EditKey::Tab);
        key(&mut edit, &shown, EditKey::Tab);
        assert_eq!(key(&mut edit, &shown, EditKey::Char('r')), Answer::Took);
        // The line starts with the name as it shows.
        assert_eq!(edit.typing.as_deref(), Some("upload scans"));
        for _ in 0.."scans".len() {
            key(&mut edit, &shown, EditKey::Backspace);
        }
        for k in [EditKey::Char('a'), EditKey::Space, EditKey::Char('v')] {
            assert_eq!(key(&mut edit, &shown, k), Answer::Took);
        }
        // Keys of the picture type while the line takes the typing.
        key(&mut edit, &shown, EditKey::Char('h'));
        key(&mut edit, &shown, EditKey::Tab);
        assert_eq!(edit.typing.as_deref(), Some("upload a vh"));
        assert_eq!(edit.selected.as_deref(), Some("upload"));
        assert_eq!(
            key(&mut edit, &shown, EditKey::Enter),
            Answer::Change(EditChange::Rename {
                key: "upload".to_string(),
                name: Some("upload a vh".to_string())
            })
        );
        // The line stays until the store kept the name.
        assert!(edit.typing());
        edit.renamed();
        assert!(!edit.typing());
    }

    #[test]
    fn an_empty_name_gives_back_the_agents_and_esc_keeps_the_old_one() {
        let shown = three();
        let mut edit = FeatureEdit::default();
        key(&mut edit, &shown, EditKey::Tab);
        key(&mut edit, &shown, EditKey::Char('r'));
        edit.typing = Some("   ".to_string());
        assert_eq!(
            key(&mut edit, &shown, EditKey::Enter),
            Answer::Change(EditChange::Rename {
                key: "browse".to_string(),
                name: None
            })
        );
        assert_eq!(key(&mut edit, &shown, EditKey::Esc), Answer::Took);
        assert!(!edit.typing());
        assert_eq!(edit.selected.as_deref(), Some("browse"));
    }

    #[test]
    fn a_refused_name_shows_until_the_next_key() {
        let shown = three();
        let mut edit = FeatureEdit::default();
        key(&mut edit, &shown, EditKey::Tab);
        key(&mut edit, &shown, EditKey::Char('r'));
        edit.refuse("another feature is already called upload scans");
        assert!(edit.refused.is_some());
        key(&mut edit, &shown, EditKey::Char('x'));
        assert_eq!(edit.refused, None);
        assert!(edit.typing());
    }

    #[test]
    fn h_hides_and_the_selection_moves_on() {
        let shown = three();
        let mut edit = FeatureEdit::default();
        key(&mut edit, &shown, EditKey::Tab);
        assert_eq!(
            key(&mut edit, &shown, EditKey::Char('h')),
            Answer::Change(EditChange::Hide("browse".to_string()))
        );
        assert_eq!(edit.selected.as_deref(), Some("upload"));
        edit.selected = Some("delete".to_string());
        assert_eq!(
            key(&mut edit, &shown, EditKey::Char('h')),
            Answer::Change(EditChange::Hide("delete".to_string()))
        );
        assert_eq!(edit.selected.as_deref(), Some("upload"));
        // The last feature stays: the picture would be empty.
        let one = &shown[..1];
        let mut edit = FeatureEdit::default();
        key(&mut edit, one, EditKey::Tab);
        assert_eq!(
            key(&mut edit, one, EditKey::Char('h')),
            Answer::Change(EditChange::KeepLast)
        );
        assert_eq!(edit.selected.as_deref(), Some("browse"));
        assert_eq!(edit.refused.as_deref(), Some(LAST_FEATURE));
        key(&mut edit, one, EditKey::Tab);
        assert_eq!(edit.refused, None, "it shows until the next key");
    }

    /// `browse` selected, with its second block.
    fn on_block() -> (Vec<Shown>, FeatureEdit) {
        let shown = three();
        let mut edit = FeatureEdit::default();
        key(&mut edit, &shown, EditKey::Tab);
        (shown, edit)
    }

    #[test]
    fn the_arrows_step_through_the_blocks_of_the_selected_feature() {
        let (shown, mut edit) = on_block();
        assert_eq!(key(&mut edit, &shown, EditKey::Right), Answer::Took);
        assert_eq!(edit.block.as_deref(), Some("a.ts#browseOne"));
        key(&mut edit, &shown, EditKey::Down);
        assert_eq!(edit.block.as_deref(), Some("a.ts#browseTwo"));
        // The last block stays at the end.
        key(&mut edit, &shown, EditKey::Right);
        assert_eq!(edit.block.as_deref(), Some("a.ts#browseTwo"));
        key(&mut edit, &shown, EditKey::Up);
        assert_eq!(edit.block.as_deref(), Some("a.ts#browseOne"));
        // From the feature, left starts at its last block.
        let (shown, mut edit) = on_block();
        key(&mut edit, &shown, EditKey::Left);
        assert_eq!(edit.block.as_deref(), Some("a.ts#browseTwo"));
        // Esc leaves the block, then the feature.
        assert_eq!(key(&mut edit, &shown, EditKey::Esc), Answer::Took);
        assert_eq!(edit.block, None);
        assert_eq!(edit.selected.as_deref(), Some("browse"));
        // With nothing selected the arrows pass to the picture.
        let mut none = FeatureEdit::default();
        assert_eq!(key(&mut none, &shown, EditKey::Right), Answer::Pass);
    }

    #[test]
    fn the_keys_of_a_feature_still_work_with_a_block_selected() {
        let (shown, mut edit) = on_block();
        key(&mut edit, &shown, EditKey::Right);
        assert_eq!(key(&mut edit, &shown, EditKey::Char('e')), Answer::Pass);
        assert!(edit.block.is_some());
        key(&mut edit, &shown, EditKey::Tab);
        assert_eq!(edit.selected.as_deref(), Some("upload"));
        assert_eq!(edit.block, None);
        key(&mut edit, &shown, EditKey::Right);
        assert_eq!(
            key(&mut edit, &shown, EditKey::Enter),
            Answer::Change(EditChange::Walk("upload".to_string()))
        );
        key(&mut edit, &shown, EditKey::Right);
        key(&mut edit, &shown, EditKey::Char('r'));
        assert!(edit.typing());
    }

    #[test]
    fn space_lifts_the_block_and_up_and_down_carry_it_to_the_ends() {
        let (shown, mut edit) = on_block();
        key(&mut edit, &shown, EditKey::Right);
        // Space with only a feature selected does nothing of its own.
        let (_, mut feature) = on_block();
        assert_eq!(key(&mut feature, &shown, EditKey::Space), Answer::Pass);
        assert_eq!(key(&mut edit, &shown, EditKey::Space), Answer::Took);
        assert_eq!(edit.carry.as_deref(), Some("browse"));
        // Up at the first feature stays there.
        assert_eq!(key(&mut edit, &shown, EditKey::Up), Answer::Took);
        assert_eq!(edit.carry.as_deref(), Some("browse"));
        let carry = |to: &str| {
            Answer::Change(EditChange::Carry {
                function: "a.ts#browseOne".to_string(),
                to: to.to_string(),
            })
        };
        assert_eq!(key(&mut edit, &shown, EditKey::Down), carry("upload"));
        assert_eq!(key(&mut edit, &shown, EditKey::Down), carry("delete"));
        // Down at the last feature stays there.
        assert_eq!(key(&mut edit, &shown, EditKey::Down), Answer::Took);
        assert_eq!(edit.carry.as_deref(), Some("delete"));
        // Other keys wait while it is carried.
        for k in [EditKey::Tab, EditKey::Char('h'), EditKey::Right] {
            assert_eq!(key(&mut edit, &shown, k), Answer::Took);
        }
        assert_eq!(edit.selected.as_deref(), Some("browse"));
        assert_eq!(key(&mut edit, &shown, EditKey::Up), carry("upload"));
    }

    #[test]
    fn enter_puts_the_block_where_it_hovers_and_esc_puts_it_back() {
        let (shown, mut edit) = on_block();
        key(&mut edit, &shown, EditKey::Right);
        key(&mut edit, &shown, EditKey::Space);
        key(&mut edit, &shown, EditKey::Down);
        assert_eq!(
            key(&mut edit, &shown, EditKey::Enter),
            Answer::Change(EditChange::Move {
                function: "a.ts#browseOne".to_string(),
                to: "upload".to_string()
            })
        );
        // The block stays selected, in the feature it went to.
        assert_eq!(edit.selected.as_deref(), Some("upload"));
        assert_eq!(edit.block.as_deref(), Some("a.ts#browseOne"));
        assert!(!edit.carrying());

        let (shown, mut edit) = on_block();
        key(&mut edit, &shown, EditKey::Right);
        key(&mut edit, &shown, EditKey::Space);
        key(&mut edit, &shown, EditKey::Down);
        assert_eq!(
            key(&mut edit, &shown, EditKey::Esc),
            Answer::Change(EditChange::PutBack)
        );
        assert_eq!(edit.selected.as_deref(), Some("browse"));
        assert!(!edit.carrying());

        // Enter over the feature it came from puts it down unchanged.
        key(&mut edit, &shown, EditKey::Space);
        assert_eq!(key(&mut edit, &shown, EditKey::Enter), Answer::Took);
        assert!(!edit.carrying());
    }

    #[test]
    fn a_selection_that_is_gone_is_dropped() {
        let shown = three();
        let mut edit = FeatureEdit {
            selected: Some("gone".to_string()),
            ..FeatureEdit::default()
        };
        edit.keep_to(&shown);
        assert_eq!(edit, FeatureEdit::default());
    }

    #[test]
    fn carry_to_moves_the_lifted_block_to_the_clicked_feature() {
        let (shown, mut edit) = on_block();
        key(&mut edit, &shown, EditKey::Right);
        // Not carrying yet: passes.
        assert_eq!(carry_to(&mut edit, &shown, "delete"), Answer::Pass);
        key(&mut edit, &shown, EditKey::Space);
        // Already hovering over browse: stays without a new Carry change.
        assert_eq!(carry_to(&mut edit, &shown, "browse"), Answer::Took);
        // Carrying directly to delete skips upload cleanly.
        assert_eq!(
            carry_to(&mut edit, &shown, "delete"),
            Answer::Change(EditChange::Carry {
                function: "a.ts#browseOne".to_string(),
                to: "delete".to_string(),
            })
        );
        assert_eq!(edit.carry.as_deref(), Some("delete"));
        // Unknown feature passes and leaves carry unchanged.
        assert_eq!(carry_to(&mut edit, &shown, "missing"), Answer::Pass);
        assert_eq!(edit.carry.as_deref(), Some("delete"));
    }
}

/// The picture by feature with a feature selected, renamed, refused and
/// hidden, drawn with no window.
#[cfg(test)]
mod frames {
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    use gpui::{Bounds, FontWeight, Hsla};
    use und_core::store::Store;

    use super::*;
    use crate::canvas::parts::{sample, PartsPicture};
    use crate::canvas::parts_frame::{
        build_frame, ActionKey, DrawOp, EditView, Frame, FrameInput, Measure, PartsColors,
        PartsMode, Thing, FIRST_CAMERA,
    };
    use crate::canvas::parts_svg::{fonts_folder, to_svg, FontMeasure};
    use crate::theme::ThemeTokens;

    const ROOM: (f32, f32) = (1424.0, 838.0);
    const UPLOAD: &str = "uploading-a-video";
    const PAST: &str = "looking-at-past-scans";
    const KEEP: &str = "keeping-scans-on-the-server";
    /// The function carried in the tests: from "uploading a video" to
    /// "looking at past scans". It sends a request, so a bridge starts at
    /// its block.
    const MOVED: &str = "src/api.ts#uploadVideo";

    fn colors() -> &'static PartsColors {
        static COLORS: OnceLock<PartsColors> = OnceLock::new();
        COLORS.get_or_init(|| PartsColors::of(&ThemeTokens::static_noir()))
    }

    fn measure() -> &'static FontMeasure {
        static MEASURE: OnceLock<FontMeasure> = OnceLock::new();
        MEASURE.get_or_init(|| FontMeasure::new(&fonts_folder()))
    }

    fn store_of(root: &Path) -> Store {
        Store::open(&Store::default_path(root)).unwrap()
    }

    /// The web app sample as the agent left it.
    fn plain() -> &'static PartsPicture {
        static PICTURE: OnceLock<PartsPicture> = OnceLock::new();
        PICTURE.get_or_init(|| sample::explained("edit-plain", |_| {}).1)
    }

    /// The same with "uploading a video" renamed.
    fn renamed() -> &'static PartsPicture {
        static PICTURE: OnceLock<PartsPicture> = OnceLock::new();
        PICTURE.get_or_init(|| {
            sample::explained("edit-renamed", |root| {
                store_of(root)
                    .rename_feature(UPLOAD, Some("sending a video in"))
                    .unwrap();
            })
            .1
        })
    }

    /// The renamed picture with "looking at past scans" hidden, after the
    /// agent stored its answer again.
    fn hidden() -> &'static PartsPicture {
        static PICTURE: OnceLock<PartsPicture> = OnceLock::new();
        PICTURE.get_or_init(|| {
            sample::explained("edit-hidden", |root| {
                let mut store = store_of(root);
                store
                    .rename_feature(UPLOAD, Some("sending a video in"))
                    .unwrap();
                store.hide_feature(PAST, true).unwrap();
                // An agent run stores its answer again.
                let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
                let answer =
                    std::fs::read_to_string(repository.join("crates/core/tests/explain/good.json"))
                        .unwrap();
                und_core::explain::apply_features(&mut store, &answer, "Claude Code").unwrap();
            })
            .1
        })
    }

    /// The web app sample with `uploadVideo` lifted and carried over "looking
    /// at past scans": the picture the app makes while it is carried.
    fn carried() -> &'static PartsPicture {
        static PICTURE: OnceLock<PartsPicture> = OnceLock::new();
        PICTURE.get_or_init(|| carried_over(PAST))
    }

    /// The same, carried over "keeping scans on the server".
    fn carried_last() -> &'static PartsPicture {
        static PICTURE: OnceLock<PartsPicture> = OnceLock::new();
        PICTURE.get_or_init(|| carried_over(KEEP))
    }

    /// The pictures a block of "uploading a video" can lead to, for the
    /// view held still during a carry.
    fn carry_pictures() -> Vec<std::rc::Rc<PartsPicture>> {
        [plain(), carried(), carried_last()]
            .into_iter()
            .map(|picture| std::rc::Rc::new(picture.clone()))
            .collect()
    }

    fn carried_over(to: &str) -> PartsPicture {
        sample::explained_with(
            &format!("edit-carry-{to}"),
            |_| {},
            |index, root, picture| {
                let explained = &features(picture).said.explained;
                picture
                    .with_features(index, &moved(explained, MOVED, to), "scan-videos", root)
                    .unwrap()
            },
        )
        .2
    }

    /// The sample after `uploadVideo` was moved in the store, and the agent
    /// stored its answer again.
    fn landed() -> &'static PartsPicture {
        static PICTURE: OnceLock<PartsPicture> = OnceLock::new();
        PICTURE.get_or_init(|| {
            sample::explained("edit-moved", |root| {
                let mut store = store_of(root);
                store.move_function(MOVED, PAST).unwrap();
                let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
                let answer =
                    std::fs::read_to_string(repository.join("crates/core/tests/explain/good.json"))
                        .unwrap();
                und_core::explain::apply_features(&mut store, &answer, "Claude Code").unwrap();
            })
            .1
        })
    }

    /// The sample after `uploadVideo` was moved in the store, as the app
    /// shows it right after `Enter`.
    fn moved_now() -> &'static PartsPicture {
        static PICTURE: OnceLock<PartsPicture> = OnceLock::new();
        PICTURE.get_or_init(|| {
            sample::explained("edit-moved-now", |root| {
                store_of(root).move_function(MOVED, PAST).unwrap();
            })
            .1
        })
    }

    /// Block `id` selected in feature `key`, standing `lift` high.
    fn on_block<'a>(
        picture: &'a PartsPicture,
        key: &str,
        id: &str,
        lift: f32,
        carrying: bool,
    ) -> Option<EditView<'a>> {
        let f = features(picture);
        Some(EditView {
            block: Some(block_of(&f.scene, &f.said, key, id).expect("the block stands there")),
            lift,
            carrying,
            ..selected(picture, key).unwrap()
        })
    }

    /// The box of block `at`'s faces in `frame`.
    fn block_box(frame: &Frame, at: BlockRef) -> Bounds<f32> {
        let points: Vec<gpui::Point<f32>> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Polygon { points, what, .. } if *what == Thing::Block(at) => {
                    Some(points.clone())
                }
                _ => None,
            })
            .flatten()
            .collect();
        assert!(!points.is_empty(), "block {at:?} is drawn");
        let (mut lo, mut hi) = (points[0], points[0]);
        for p in &points {
            lo = gpui::point(lo.x.min(p.x), lo.y.min(p.y));
            hi = gpui::point(hi.x.max(p.x), hi.y.max(p.y));
        }
        Bounds {
            origin: lo,
            size: gpui::size(hi.x - lo.x, hi.y - lo.y),
        }
    }

    fn features(picture: &PartsPicture) -> &crate::canvas::parts::FeaturePicture {
        picture.features.as_ref().unwrap()
    }

    fn ground(picture: &PartsPicture, key: &str) -> usize {
        let f = features(picture);
        ground_of(&f.scene, &f.said.explained, key).unwrap()
    }

    struct Moment<'a> {
        picture: &'a PartsPicture,
        edit: Option<EditView<'a>>,
        hiding: Option<(usize, f32)>,
        /// The name of the feature just hidden.
        hid: Option<&'a str>,
        closing: Option<(&'a PartsPicture, f32)>,
        held: Option<(&'a [std::rc::Rc<PartsPicture>], f32)>,
        /// Where each note's line ended in the last frame, as the app
        /// keeps it.
        notes_were: [Option<gpui::Point<f32>>; 3],
        t: f32,
        reduce_motion: bool,
        room: (f32, f32),
        /// The pointer, and the feature whose name it is on.
        pointer: Option<gpui::Point<f32>>,
        hover_feature: Option<usize>,
        hover_morph: Option<f32>,
        /// Now, in ms since 1970, for the hint over the agent's words.
        now_ms: i64,
    }

    impl<'a> Moment<'a> {
        fn of(picture: &'a PartsPicture) -> Self {
            Moment {
                picture,
                edit: None,
                hiding: None,
                hid: None,
                closing: None,
                held: None,
                notes_were: [None; 3],
                t: 30.0,
                reduce_motion: true,
                room: ROOM,
                pointer: None,
                hover_feature: None,
                hover_morph: None,
                now_ms: 0,
            }
        }
    }

    fn frame(m: &Moment) -> Frame {
        let f = features(m.picture);
        build_frame(
            &FrameInput {
                scene: &f.scene,
                words: &f.words,
                camera: FIRST_CAMERA,
                colors: colors(),
                size: m.room,
                t: m.t,
                reduce_motion: m.reduce_motion,
                pointer: m.pointer,
                press: None,
                follow: m.notes_were,
                mode: PartsMode {
                    can_follow: m.picture.first_way().is_some(),
                    explained: Some(crate::canvas::parts_features::ExplainedMode {
                        agent: &f.said.explained.agent,
                        words: Some(&f.said),
                        progress: crate::canvas::parts_features::Progress::Shown,
                    }),
                    walk: m
                        .picture
                        .features
                        .as_ref()
                        .and_then(|f| Some(f.said.explained.features[f.lead()?].name.as_str())),
                    edit: m.edit,
                    hiding: m.hiding,
                    hid: m.hid,
                    closing: m.closing.map(|(old, share)| {
                        let old = features(old);
                        (&old.scene, &old.said.explained, share)
                    }),
                    held_fit: m.held,
                    hover_feature: m.hover_feature,
                    hover_morph: m.hover_morph,
                    now_ms: m.now_ms,
                    ..PartsMode::default()
                },
            },
            measure(),
        )
    }

    fn selected<'a>(picture: &'a PartsPicture, key: &str) -> Option<EditView<'a>> {
        Some(EditView {
            ground: ground(picture, key),
            typing: None,
            refused: None,
            block: None,
            lift: 0.0,
            carrying: false,
        })
    }

    fn text_of(frame: &Frame, what: Thing) -> Vec<(String, Bounds<f32>, f32, FontWeight, Hsla)> {
        frame
            .ops
            .iter()
            .filter(|op| op.what() == what)
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    at,
                    size,
                    line_height,
                    weight,
                    color,
                    ..
                } => Some((
                    text.clone(),
                    Bounds {
                        origin: *at,
                        size: gpui::size(
                            measure().width(text, *size, *weight, false),
                            *line_height,
                        ),
                    },
                    *size,
                    *weight,
                    *color,
                )),
                _ => None,
            })
            .collect()
    }

    fn keys(frame: &Frame) -> Vec<(ActionKey, gpui::Point<f32>)> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Button {
                    drawing,
                    what: Thing::Key(key),
                } => Some((*key, drawing.ring.bounds.origin)),
                _ => None,
            })
            .collect()
    }

    /// The box of the button of `key`, its edge included.
    fn button_of(frame: &Frame, key: ActionKey) -> Option<Bounds<f32>> {
        frame.ops.iter().find_map(|op| match op {
            DrawOp::Button { drawing, what } if *what == Thing::Key(key) => {
                let ring = drawing.ring.bounds;
                Some(Bounds {
                    origin: ring.origin,
                    size: gpui::size(ring.size.width, ring.size.height + 2.0),
                })
            }
            _ => None,
        })
    }

    fn has_rim(frame: &Frame, g: usize) -> bool {
        frame.ops.iter().any(|op| op.what() == Thing::Rim(g))
    }

    fn overlap(a: &Bounds<f32>, b: &Bounds<f32>) -> bool {
        a.origin.x < b.origin.x + b.size.width
            && b.origin.x < a.origin.x + a.size.width
            && a.origin.y < b.origin.y + b.size.height
            && b.origin.y < a.origin.y + a.size.height
    }

    /// The box of every block face drawn at full strength, on the screen.
    /// The tops of the blocks drawn in full.
    fn block_tops(frame: &Frame) -> Vec<Bounds<f32>> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Polygon {
                    points,
                    fill,
                    what: Thing::Block(_),
                    ..
                } if fill.a > 0.5 => {
                    let (mut lo, mut hi) = (points[0], points[0]);
                    for p in points {
                        lo = gpui::point(lo.x.min(p.x), lo.y.min(p.y));
                        hi = gpui::point(hi.x.max(p.x), hi.y.max(p.y));
                    }
                    Some(Bounds {
                        origin: lo,
                        size: gpui::size(hi.x - lo.x, hi.y - lo.y),
                    })
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_selected_block_stands_up_with_its_key_next_to_it() {
        let picture = plain();
        let f = features(picture);
        let at = block_of(&f.scene, &f.said, UPLOAD, MOVED).unwrap();
        let feature = frame(&Moment {
            edit: selected(picture, UPLOAD),
            ..Moment::of(picture)
        });
        let lift = crate::canvas::parts::SELECTED_LIFT;
        let frame = frame(&Moment {
            edit: on_block(picture, UPLOAD, MOVED, lift, false),
            ..Moment::of(picture)
        });
        // It stands up from its ground and casts a shadow on it.
        let (was, now) = (block_box(&feature, at), block_box(&frame, at));
        assert!((was.origin.y - now.origin.y - 44.0 * lift).abs() < 0.5);
        assert!(frame.ops.iter().any(|op| op.what() == Thing::Shadow));
        assert!(!feature.ops.iter().any(|op| op.what() == Thing::Shadow));
        // Its feature stays lit by its edge.
        assert!(has_rim(&frame, at.ground));
        // Next to it, and only there: Space "move".
        let said = text_of(&frame, Thing::KeyWords(ActionKey::Move));
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].0, "Move");
        let button = button_of(&frame, ActionKey::Move).expect("the button is drawn");
        // Within reach of the block, on its right.
        let middle = button.origin.y + button.size.height / 2.0;
        assert!(middle > now.origin.y - 60.0 && middle < now.origin.y + now.size.height + 60.0);
        assert!(button.origin.x > now.origin.x + now.size.width);
        assert!(button.origin.x + button.size.width < ROOM.0);
        for key in [ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide] {
            assert!(button_of(&frame, key).is_none(), "{key:?}");
        }
        assert_eq!(
            keys(&frame)
                .iter()
                .filter(|(key, _)| *key == ActionKey::Move)
                .count(),
            1
        );
    }

    #[test]
    fn a_carried_block_hovers_over_the_lit_feature_where_it_would_stand() {
        let picture = carried();
        let f = features(picture);
        let past = ground(picture, PAST);
        let at = block_of(&f.scene, &f.said, PAST, MOVED).unwrap();
        assert_eq!(at.ground, past);
        let still = frame(&Moment::of(picture));
        let frame = frame(&Moment {
            edit: on_block(picture, PAST, MOVED, 1.0, true),
            ..Moment::of(picture)
        });
        // The feature it would go to is lit by its edge, as a selected
        // one is; the one it came from is not.
        assert!(has_rim(&frame, past));
        assert!(!has_rim(&frame, ground(picture, UPLOAD)));
        // It rises clear of the ground, over every other block, with a
        // shadow below, in the accent.
        let (was, now) = (block_box(&still, at), block_box(&frame, at));
        let rise = was.origin.y - now.origin.y;
        assert!((23.5..=128.5).contains(&rise), "it rises {rise} px");
        assert!(frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Polygon { edge: Some(edge), what, .. }
                if *what == Thing::Block(at) && *edge == colors().accent
        )));
        // Its neighbors on that ground are not lit: only it stands out.
        let lit_others = frame.ops.iter().any(|op| {
            matches!(
                op,
                DrawOp::Polygon { edge: Some(edge), what: Thing::Block(other), .. }
                    if *other != at && other.ground == at.ground && *edge == colors().accent
            )
        });
        assert!(!lit_others);
        let last_block = frame
            .ops
            .iter()
            .rposition(|op| matches!(op.what(), Thing::Block(_)))
            .unwrap();
        assert_eq!(frame.ops[last_block].what(), Thing::Block(at));
        let shadow = frame
            .ops
            .iter()
            .position(|op| op.what() == Thing::Shadow)
            .unwrap();
        let first_mine = frame
            .ops
            .iter()
            .position(|op| op.what() == Thing::Block(at))
            .unwrap();
        assert!(shadow < first_mine);
        // Next to it: Enter "put it here", then Esc "put back".
        let mut x = now.origin.x + now.size.width;
        for (key, words) in [
            (ActionKey::PutHere, "Put it here"),
            (ActionKey::PutBack, "Put it back"),
        ] {
            let said = &text_of(&frame, Thing::KeyWords(key))[0];
            assert_eq!(said.0, words);
            let button = button_of(&frame, key).expect("the button is drawn");
            assert!(button.origin.x > x - 400.0, "{words} comes after");
            x = button.origin.x + button.size.width;
        }
        assert!(x < ROOM.0);
        assert!(text_of(&frame, Thing::KeyWords(ActionKey::Move)).is_empty());
        // It hovers where the move puts it: the picture after the move
        // is the same.
        assert_eq!(f.scene, features(landed()).scene);
    }

    /// An areas sample with the first feature's first block carried over
    /// its last feature: the picture, the block's id, and both keys.
    fn carried_on_areas(name: &str) -> (PartsPicture, String, String, String) {
        sample::areas_made(
            name,
            |_| {},
            |index, root, picture| {
                let f = features(picture);
                let all = shown(&f.scene, &f.said);
                let from = all.iter().find(|s| !s.blocks.is_empty()).unwrap();
                let to = all.iter().rfind(|s| s.key != from.key).unwrap();
                let id = from.blocks[0].clone();
                let explained = moved(&f.said.explained, &id, &to.key);
                let carried = picture
                    .with_features(index, &explained, name, root)
                    .unwrap();
                (carried, id, from.key.clone(), to.key.clone())
            },
        )
        .2
    }

    #[test]
    fn a_block_is_carried_the_same_way_on_areas() {
        for name in ["typescript", "rust"] {
            let (picture, id, from, to) = carried_on_areas(name);
            let f = features(&picture);
            let at = block_of(&f.scene, &f.said, &to, &id).expect("it hovers over its new area");
            assert_eq!(block_of(&f.scene, &f.said, &from, &id), None, "{name}");
            let frame = frame(&Moment {
                edit: on_block(&picture, &to, &id, 1.0, true),
                ..Moment::of(&picture)
            });
            assert!(has_rim(&frame, at.ground), "{name}");
            assert!(frame.ops.iter().any(|op| op.what() == Thing::Shadow));
            let block = block_box(&frame, at);
            for key in [ActionKey::PutHere, ActionKey::PutBack] {
                let said = &text_of(&frame, Thing::KeyWords(key))[0];
                assert!(
                    said.1.origin.x + said.1.size.width < ROOM.0,
                    "{name} {key:?}"
                );
                assert!(!overlap(&said.1, &block), "{name} {key:?}");
            }
        }
    }

    /// Every function of `picture` carried over every other feature: the
    /// picture while it hovers there, the function and the feature.
    fn every_carry(
        index: &und_core::view::GraphIndex,
        root: &Path,
        picture: &PartsPicture,
        name: &str,
    ) -> Vec<(PartsPicture, String, String)> {
        let f = features(picture);
        let all = shown(&f.scene, &f.said);
        let mut carries = Vec::new();
        for from in &all {
            for id in &from.blocks {
                for to in all.iter().filter(|to| to.key != from.key) {
                    let explained = moved(&f.said.explained, id, &to.key);
                    if let Some(carried) = picture.with_features(index, &explained, name, root) {
                        carries.push((carried, id.clone(), to.key.clone()));
                    }
                }
            }
        }
        carries
    }

    /// What is wrong with one carry's frame: a name the block or its keys
    /// cover (`covered`), and keys out of reach or too near an edge, block
    /// or text (`crowded`).
    fn carry_faults(
        picture: &PartsPicture,
        id: &str,
        to: &str,
        edge_room: f32,
    ) -> (Vec<String>, Vec<String>) {
        use crate::canvas::parts_frame::{marks_of, Mark};
        let f = features(picture);
        let at = block_of(&f.scene, &f.said, to, id).unwrap();
        let frame = frame(&Moment {
            edit: on_block(picture, to, id, 1.0, true),
            ..Moment::of(picture)
        });
        let block = block_box(&frame, at);
        let row_things = [
            Thing::Key(ActionKey::PutHere),
            Thing::Key(ActionKey::PutBack),
            Thing::KeyWords(ActionKey::PutHere),
            Thing::KeyWords(ActionKey::PutBack),
        ];
        let row: Vec<Mark> = frame
            .ops
            .iter()
            .filter(|op| row_things.contains(&op.what()))
            .flat_map(|op| marks_of(op, measure()))
            .collect();
        let block_mark = Mark::Box(block);
        let what = format!("{id} over {to}");
        let mut covered = Vec::new();
        let mut crowded = Vec::new();
        for op in &frame.ops {
            // A note's words count; its line and mark may pass behind it.
            let is_name = match op.what() {
                Thing::BlockName(other) => other != at,
                Thing::FeatureName(_) | Thing::Tag(_) => true,
                Thing::Note(_) => matches!(op, DrawOp::Text { .. }),
                _ => false,
            };
            if is_name {
                for mark in marks_of(op, measure()) {
                    if mark.near_mark(&block_mark, 0.0) {
                        covered.push(format!("{what}: the block covers {:?}", op.what()));
                    }
                    if row.iter().any(|mine| mark.near_mark(mine, 0.0)) {
                        covered.push(format!("{what}: the keys cover {:?}", op.what()));
                    }
                }
            }
            // The keys keep their room from everything but the block's
            // own drawing and themselves.
            let own = matches!(op.what(), Thing::Block(b) | Thing::BlockName(b) if b == at)
                || matches!(op.what(), Thing::Light(_))
                || row_things.contains(&op.what())
                || matches!(
                    op,
                    DrawOp::Line {
                        what: Thing::Shadow,
                        ..
                    }
                );
            let room = if crate::canvas::parts_frame::is_edge(op.what()) {
                edge_room
            } else {
                23.0
            };
            if !own
                && marks_of(op, measure())
                    .iter()
                    .any(|mark| row.iter().any(|mine| mark.near_mark(mine, room)))
            {
                crowded.push(format!("{what}: the keys are near {:?}", op.what()));
            }
        }
        // The nearest point of the row to the block.
        let gap = (0..=200)
            .step_by(2)
            .map(|n| n as f32)
            .find(|&pad| row.iter().any(|mine| mine.near_mark(&block_mark, pad)));
        match gap {
            Some(gap) if gap <= 62.0 => {}
            Some(gap) => crowded.push(format!("{what}: the keys stand {gap:.0} px from the block")),
            None => crowded.push(format!("{what}: the keys stand over 200 px from the block")),
        }
        covered.dedup();
        crowded.dedup();
        (covered, crowded)
    }

    /// The room the keys next to a carried block keep from the edges of
    /// the grounds and bridges. 24 px is the aim; on dense strips there is
    /// often no such place within reach of the block.
    const EDGE_ROOM: f32 = 23.0;

    /// The carries whose place is boxed in by names: the block's box covers
    /// one wherever it hovers, up to 128 px high and 96 px to the side.
    const BOXED_IN: &[&str] = &[
        "src/store.rs#Store.open over describing-items",
        "src/util.rs#helper over describing-items",
        "src/model.rs#Item.new over describing-items",
    ];
    /// The carries whose keys find no place free of words within 60 px of
    /// the block, and stand a little farther.
    const KEYS_FARTHER: &[&str] = &[
        "src/api.ts#uploadVideo over keeping-scans-on-the-server",
        "src/client.ts#postJson over keeping-scans-on-the-server",
        "src/api.ts#listScans over keeping-scans-on-the-server",
        "src/api.ts#getScan over keeping-scans-on-the-server",
        "src/client.ts#getJson over keeping-scans-on-the-server",
    ];

    #[test]
    fn every_button_of_a_selected_feature_block_and_carry_is_where_it_is_drawn() {
        use crate::canvas::parts_buttons::button_faults;
        let picture = landed();
        let mut faults = Vec::new();
        let mut buttons = 0;
        for room in [(1280.0, 800.0), (1424.0, 838.0)] {
            let moments = [
                ("feature selected", selected(picture, UPLOAD)),
                ("block selected", on_block(picture, PAST, MOVED, 0.4, false)),
                ("block carried", on_block(picture, PAST, MOVED, 1.0, true)),
                ("name being typed", {
                    selected(picture, UPLOAD).map(|edit| EditView {
                        typing: Some("sending a video in"),
                        ..edit
                    })
                }),
            ];
            for (name, edit) in moments {
                let frame = frame(&Moment {
                    edit,
                    room,
                    ..Moment::of(picture)
                });
                buttons += keys(&frame).len();
                // The actions of a selected feature stand beside its name,
                // those of a block beside the block: never down in the
                // old row at the bottom.
                let feature = text_of(&frame, Thing::FeatureName(ground(picture, UPLOAD)));
                for (key, at) in keys(&frame) {
                    let ring_y = at.y + 16.0;
                    match (name, key) {
                        (
                            "feature selected",
                            ActionKey::WalkThis | ActionKey::Rename | ActionKey::Hide,
                        ) => {
                            let line = feature[0].1.origin.y + feature[0].1.size.height / 2.0;
                            if (ring_y - line).abs() > 40.0 {
                                faults.push(format!(
                                    "{room:?}: {key:?} is {:.0} px from the name's line",
                                    ring_y - line
                                ));
                            }
                        }
                        ("block selected", ActionKey::Move)
                        | ("block carried", ActionKey::PutHere | ActionKey::PutBack) => {
                            let moved = on_block(picture, PAST, MOVED, 1.0, true).unwrap();
                            let at_block = block_box(&frame, moved.block.unwrap());
                            let gap_y = (at_block.origin.y - ring_y)
                                .max(ring_y - (at_block.origin.y + at_block.size.height))
                                .max(0.0);
                            if gap_y > 160.0 {
                                faults.push(format!(
                                    "{name} in {room:?}: {key:?} is {gap_y:.0} px from the block"
                                ));
                            }
                        }
                        _ => {}
                    }
                }
                faults.extend(button_faults(
                    &frame.hits,
                    &frame.ops,
                    room,
                    colors().canvas,
                    &format!("{name} at {room:?}"),
                ));
            }
        }
        assert!(buttons >= 8, "{buttons} buttons were checked");
        assert!(faults.is_empty(), "{faults:#?}");
    }

    #[test]
    fn pointing_at_a_features_name_lights_it_says_how_it_works_and_shows_rename_and_hide() {
        use crate::canvas::parts_buttons::button_faults;
        let picture = landed();
        let f = features(picture);
        let mut checked = 0;
        let mut faults = Vec::new();
        for room in [(1280.0, 800.0), (1424.0, 838.0)] {
            for shown in &f.said.explained.features {
                let Some(g) = ground_of(&f.scene, &f.said.explained, &shown.key) else {
                    continue;
                };
                let rest = frame(&Moment {
                    room,
                    ..Moment::of(picture)
                });
                let name = &text_of(&rest, Thing::FeatureName(g));
                let Some(name) = name.first() else { continue };
                let at = gpui::point(
                    name.1.origin.x + name.1.size.width / 2.0,
                    name.1.origin.y + name.1.size.height / 2.0,
                );
                let frame = frame(&Moment {
                    room,
                    pointer: Some(at),
                    hover_feature: Some(g),
                    ..Moment::of(picture)
                });
                let what = format!("{} at {room:?}", shown.key);
                checked += 1;
                // The hint by the pointer.
                let hint = text_of(&frame, Thing::PointerHint);
                if hint.first().map(|h| h.0.as_str()) != Some("click to see how it works") {
                    faults.push(format!("{what}: hint {:?}", hint.first().map(|h| &h.0)));
                }
                // Rename and hide beside the name, not "how it works": a
                // click already does that.
                let buttons: Vec<ActionKey> =
                    keys(&frame).into_iter().map(|(key, _)| key).collect();
                if buttons
                    .iter()
                    .filter(|key| matches!(key, ActionKey::Rename | ActionKey::Hide))
                    .count()
                    != 2
                    || buttons.contains(&ActionKey::WalkThis)
                {
                    faults.push(format!("{what}: buttons {buttons:?}"));
                }
                let line = name.1.origin.y + name.1.size.height / 2.0;
                for (key, place) in keys(&frame) {
                    if matches!(key, ActionKey::Rename | ActionKey::Hide)
                        && (place.y + 20.0 - line).abs() > 40.0
                    {
                        faults.push(format!("{what}: {key:?} is not on the name's line"));
                    }
                }
                // No hint covers a name.
                if let Some((_, hint, ..)) = hint.first() {
                    for op in &frame.ops {
                        let is_name = matches!(
                            op.what(),
                            Thing::FeatureName(_)
                                | Thing::BlockName(_)
                                | Thing::GroundName(_)
                                | Thing::FileName(_)
                                | Thing::TopLine
                        );
                        if is_name && marks_overlap(op, hint) {
                            faults.push(format!("{what}: the hint covers {:?}", op.what()));
                        }
                    }
                }
                faults.extend(button_faults(
                    &frame.hits,
                    &frame.ops,
                    room,
                    colors().canvas,
                    &what,
                ));
            }
        }
        assert!(checked >= 4, "{checked} feature names were checked");
        assert!(faults.is_empty(), "{} faults: {faults:#?}", faults.len());
    }

    /// Whether the words or shape of `op` overlap `hint`.
    fn marks_overlap(op: &DrawOp, hint: &Bounds<f32>) -> bool {
        crate::canvas::parts_frame::marks_of(op, measure())
            .iter()
            .any(|mark| mark.near_mark(&crate::canvas::parts_frame::Mark::Box(*hint), 0.0))
    }

    #[test]
    fn the_buttons_of_a_hovered_name_grow_out_of_one_drop_split_and_merge_back() {
        let picture = landed();
        let g = ground(picture, UPLOAD);
        let at = |m: f32| {
            frame(&Moment {
                hover_feature: Some(g),
                hover_morph: Some(m),
                ..Moment::of(picture)
            })
        };
        // The drop (a blob of glass, no button) and the blobs' widths.
        let blob_width = |frame: &Frame| {
            frame.ops.iter().find_map(|op| match op {
                DrawOp::Button {
                    drawing,
                    what: Thing::KeyLens(ActionKey::Rename),
                } => Some((drawing.ring.bounds.size.width, drawing.face.top.a)),
                _ => None,
            })
        };
        let circles = |frame: &Frame| -> Vec<f32> {
            frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Button {
                        drawing,
                        what: Thing::Key(ActionKey::Rename | ActionKey::Hide),
                    } => Some(drawing.ring.bounds.origin.x),
                    _ => None,
                })
                .collect()
        };
        let start = at(0.0);
        // At the very start it is still faint, and no wider than a circle.
        if let Some((width, _)) = blob_width(&start) {
            assert!(width <= 40.5, "{width}");
        }
        assert!(
            circles(&start).is_empty(),
            "at the start there is only the drop"
        );
        let growing = at(0.5);
        let wider = blob_width(&growing).expect("a stretching blob");
        assert!(wider.0 > 40.0 + 10.0, "the drop stretches: {wider:?}");
        assert!(circles(&growing).is_empty());
        // Two circles at the end, apart; the click boxes are there.
        let full = at(1.0);
        let xs = circles(&full);
        assert_eq!(xs.len(), 2);
        assert!(xs[1] - xs[0] >= 40.0, "split into two: {xs:?}");
        assert!(blob_width(&full).is_none(), "the drop is gone");
        assert!(full
            .hits
            .iter()
            .any(|hit| hit.target == crate::canvas::parts_frame::Target::Key(ActionKey::Hide)));
        // The spring takes the second one a little past its place.
        let over = circles(&at(1.12));
        assert!(over[1] > xs[1], "{over:?} {xs:?}");
        // On the way back it is a blob again, narrowing to the drop.
        let back = blob_width(&at(0.3)).expect("a blob on the way back");
        assert!(back.0 < wider.0);
        // Settled (None) it is the two circles.
        let settled = frame(&Moment {
            hover_feature: Some(g),
            ..Moment::of(picture)
        });
        assert_eq!(circles(&settled), xs);
    }

    #[test]
    fn the_feature_stays_lit_while_the_pointer_moves_from_its_name_to_its_buttons() {
        use crate::canvas::parts::PartsState;
        use crate::canvas::parts_frame::Target;
        // The "Less motion" switch is one for the whole program, and the
        // test of the corridor sets it: this one needs it off.
        crate::platform::set_less_motion(false);
        let (root, picture) = sample::explained("edit-hover-state", |_| {});
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        // The clock stands still and moves only by hand: nothing here
        // depends on how fast the machine is.
        state.freeze_clock();
        assert!(state.show_by_feature());
        let picture = state.picture(&root).unwrap();
        let f = features(&picture);
        let g = ground_of(
            &f.scene,
            &f.said.explained,
            &f.said.explained.features[0].key,
        )
        .unwrap();
        let paint = |state: &PartsState, pointer: Option<gpui::Point<f32>>| {
            let mode = state.mode_now();
            let (scene, words) = mode.scene(&picture);
            let frame = build_frame(
                &FrameInput {
                    scene,
                    words,
                    camera: FIRST_CAMERA,
                    colors: colors(),
                    size: ROOM,
                    t: 30.0,
                    reduce_motion: true,
                    pointer,
                    press: None,
                    follow: [None; 3],
                    mode: mode.with(&picture, ROOM.0, true),
                },
                measure(),
            );
            state.memo.borrow_mut().take_dt(
                frame.view,
                frame.hits.clone(),
                frame.notes.clone(),
                gpui::point(0.0, 0.0),
                true,
                ROOM,
                0.0,
            );
            frame
        };
        let to = |p: gpui::Point<f32>| gpui::point(gpui::px(p.x), gpui::px(p.y));
        let middle = |b: &Bounds<f32>| {
            gpui::point(
                b.origin.x + b.size.width / 2.0,
                b.origin.y + b.size.height / 2.0,
            )
        };
        let rest = paint(&state, None);
        let name = text_of(&rest, Thing::FeatureName(g))[0].1;
        // On the name: it is the feature that is lit.
        state.pointer_moved(to(middle(&name)), false);
        assert_eq!(state.mode_now().hover_feature, Some(g));
        // Its buttons grow out of a drop of glass first (about 260 ms).
        let early = paint(&state, Some(middle(&name)));
        assert!(
            !early
                .hits
                .iter()
                .any(|hit| hit.target == Target::Key(ActionKey::Rename)),
            "the buttons are not there before they grew"
        );
        state.advance_clock(320.0);
        let frame = paint(&state, Some(middle(&name)));
        let rename = frame
            .hits
            .iter()
            .find(|hit| hit.target == Target::Key(ActionKey::Rename))
            .expect("rename shows beside the name");
        // Moving on to the button keeps it, so the button can be pressed.
        state.pointer_moved(to(middle(&rename.area)), false);
        assert_eq!(state.mode_now().hover_feature, Some(g));
        let frame = paint(&state, Some(middle(&rename.area)));
        assert!(frame
            .hits
            .iter()
            .any(|hit| hit.target == Target::Key(ActionKey::Hide)));
        assert!(
            text_of(&frame, Thing::PointerHint).is_empty(),
            "none on a button"
        );
        // Away from both, it goes.
        state.pointer_moved(to(gpui::point(5.0, ROOM.1 - 5.0)), false);
        // Away from both, they stay for a moment (the grace), then merge
        // back into the drop, which then goes.
        let grace = state.mode_now();
        assert_eq!((grace.hover_feature, grace.hover_morph), (Some(g), None));
        state.advance_clock(340.0);
        let leaving = state.mode_now();
        assert_eq!(leaving.hover_feature, Some(g));
        assert!(leaving.hover_morph.is_some_and(|m| m <= 1.0));
        state.advance_clock(320.0);
        let gone = state.mode_now();
        assert_eq!((gone.hover_feature, gone.hover_morph), (None, None));
    }

    #[test]
    fn the_buttons_stay_while_the_pointer_travels_from_the_name_to_each_of_them() {
        use crate::canvas::parts::PartsState;
        use crate::canvas::parts_frame::Target;
        let to = |p: gpui::Point<f32>| gpui::point(gpui::px(p.x), gpui::px(p.y));
        let middle = |b: &Bounds<f32>| {
            gpui::point(
                b.origin.x + b.size.width / 2.0,
                b.origin.y + b.size.height / 2.0,
            )
        };
        let mut steps_checked = 0;
        for less_motion in [false, true] {
            crate::platform::set_less_motion(less_motion);
            for room in [(1280.0, 800.0), (1424.0, 838.0)] {
                let (root, picture) = sample::explained("edit-hover-path", |_| {});
                let mut state = PartsState::new();
                state.open(&root, Some(picture));
                state.freeze_clock();
                assert!(state.show_by_feature());
                let picture = state.picture(&root).unwrap();
                let f = features(&picture);
                let g = ground_of(
                    &f.scene,
                    &f.said.explained,
                    &f.said.explained.features[0].key,
                )
                .unwrap();
                let paint = |state: &PartsState, pointer: Option<gpui::Point<f32>>| {
                    let mode = state.mode_now();
                    let (scene, words) = mode.scene(&picture);
                    let frame = build_frame(
                        &FrameInput {
                            scene,
                            words,
                            camera: FIRST_CAMERA,
                            colors: colors(),
                            size: room,
                            t: 30.0,
                            reduce_motion: less_motion,
                            pointer,
                            press: None,
                            follow: [None; 3],
                            mode: mode.with(&picture, room.0, less_motion),
                        },
                        measure(),
                    );
                    {
                        let mut memo = state.memo.borrow_mut();
                        memo.hover_hull = frame.hover_hull;
                        memo.take_dt(
                            frame.view,
                            frame.hits.clone(),
                            frame.notes.clone(),
                            gpui::point(0.0, 0.0),
                            less_motion,
                            room,
                            0.0,
                        );
                    }
                    frame
                };
                let rest = paint(&state, None);
                let name = text_of(&rest, Thing::FeatureName(g))[0].1;
                let from = middle(&name);
                for target in [ActionKey::Rename, ActionKey::Hide] {
                    // Onto the name, and let its buttons grow.
                    state.pointer_moved(to(from), false);
                    for _ in 0..12 {
                        paint(&state, Some(from));
                        state.advance_clock(30.0);
                    }
                    let frame = paint(&state, Some(from));
                    let aim = frame
                        .hits
                        .iter()
                        .find(|hit| hit.target == Target::Key(target))
                        .map(|hit| middle(&hit.area))
                        .expect("the button beside the name");
                    for step in 1..=10 {
                        let k = step as f32 / 10.0;
                        let at = gpui::point(
                            from.x + (aim.x - from.x) * k,
                            from.y + (aim.y - from.y) * k,
                        );
                        state.pointer_moved(to(at), false);
                        let frame = paint(&state, Some(at));
                        state.advance_clock(30.0);
                        let both = [ActionKey::Rename, ActionKey::Hide]
                            .map(|key| frame.hits.iter().any(|hit| hit.target == Target::Key(key)));
                        assert_eq!(
                            both,
                            [true, true],
                            "step {step} toward {target:?} at {room:?} (less motion {less_motion})"
                        );
                        assert_eq!(state.mode_now().hover_feature, Some(g), "step {step}");
                        steps_checked += 1;
                    }
                    // The button is reached and can be clicked.
                    let end = paint(&state, Some(aim));
                    assert_eq!(
                        state.target_at(to(aim)),
                        Some(Target::Key(target)),
                        "{target:?} is under the pointer at the end"
                    );
                    assert!(end.hits.iter().any(|hit| hit.target == Target::Key(target)));
                }
            }
        }
        crate::platform::set_less_motion(false);
        assert_eq!(steps_checked, 2 * 2 * 2 * 10);
    }

    #[test]
    fn a_carried_block_and_its_keys_cover_no_name_wherever_it_hovers() {
        let mut carries = sample::explained_with(
            "edit-every-carry",
            |_| {},
            |index, root, picture| every_carry(index, root, picture, "scan-videos"),
        )
        .2;
        for name in ["typescript", "rust"] {
            carries.extend(
                sample::areas_made(
                    name,
                    |_| {},
                    |index, root, picture| every_carry(index, root, picture, name),
                )
                .2,
            );
        }
        assert!(carries.len() > 40, "{} carries", carries.len());
        let mut covered = Vec::new();
        let mut crowded = Vec::new();
        for (picture, id, to) in &carries {
            let (c, r) = carry_faults(picture, id, to, EDGE_ROOM);
            covered.extend(c);
            crowded.extend(r);
        }
        eprintln!("{} carries", carries.len());
        for line in crowded.iter().chain(&covered) {
            eprintln!("{line}");
        }
        // No name is covered, but where the block's place is boxed in by
        // names on every side (`BOXED_IN`).
        let known =
            |line: &&String, list: &[&str]| list.iter().any(|carry| line.starts_with(carry));
        let covered: Vec<&String> = covered
            .iter()
            .filter(|line| !known(line, BOXED_IN))
            .collect();
        assert!(
            covered.is_empty(),
            "{} names covered: {covered:?}",
            covered.len()
        );
        // The keys stand within reach of their block, but where nothing
        // there is free of words (`KEYS_FARTHER`); keys with less than
        // the full room are listed, since a dense picture can have no
        // such place (`parts_edit_writes_the_crowded_carries` draws them).
        let far: Vec<&String> = crowded
            .iter()
            .filter(|line| line.contains(" px from") && !known(line, KEYS_FARTHER))
            .collect();
        assert!(
            far.is_empty(),
            "{} key rows out of reach: {far:?}",
            far.len()
        );
    }

    #[test]
    fn a_moved_function_stays_where_it_was_put_and_its_bridge_starts_beside_it() {
        let picture = landed();
        let f = features(picture);
        let past = ground(picture, PAST);
        let at = block_of(&f.scene, &f.said, PAST, MOVED).expect("it stands on its new strip");
        assert_eq!(at.ground, past);
        assert_eq!(block_of(&f.scene, &f.said, UPLOAD, MOVED), None);
        // Its request still leaves from it, on its new strip.
        assert!(f
            .scene
            .bridges
            .iter()
            .any(|bridge| bridge.from_block == Some(at) && bridge.from_slab.ground == past));
        // The block stands selected there after the move, at rest.
        let frame = frame(&Moment {
            edit: on_block(
                picture,
                PAST,
                MOVED,
                crate::canvas::parts::SELECTED_LIFT,
                false,
            ),
            ..Moment::of(picture)
        });
        assert!(has_rim(&frame, past));
        assert_eq!(text_of(&frame, Thing::KeyWords(ActionKey::Move)).len(), 1);
    }

    #[test]
    fn the_walk_of_the_feature_it_left_visits_the_block_where_it_stands_now() {
        // The sample's way of "uploading a video", with uploadVideo moved.
        let picture = moved_now();
        let f = features(picture);
        let upload = f
            .said
            .explained
            .features
            .iter()
            .position(|feature| feature.key == UPLOAD)
            .unwrap();
        let at = block_of(&f.scene, &f.said, PAST, MOVED).unwrap();
        let stop = f.walks[upload]
            .stops
            .iter()
            .find(|stop| stop.name == "uploadVideo")
            .expect("the walk still has uploadVideo");
        assert_eq!(
            stop.on,
            crate::canvas::parts_follow::StopOn::Block(at),
            "it is visited on its new strip"
        );
    }

    #[test]
    fn with_less_motion_a_block_lifts_and_lands_at_once() {
        use crate::canvas::parts::{lift_share, SELECTED_LIFT};
        // The first frame after Space, and after Enter.
        assert_eq!(lift_share(true, (Some(0.0), None), true), 1.0);
        assert_eq!(lift_share(false, (None, Some(0.0)), true), SELECTED_LIFT);
        // With motion it rises from where it stood and lands with a
        // small overshoot.
        assert_eq!(lift_share(true, (Some(0.0), None), false), SELECTED_LIFT);
        assert!(lift_share(true, (Some(0.1), None), false) > SELECTED_LIFT);
        assert!((lift_share(false, (None, Some(0.0)), false) - 1.0).abs() < 1e-4);
        let dips = (1..48)
            .any(|n| lift_share(false, (None, Some(n as f32 * 0.01)), false) < SELECTED_LIFT);
        assert!(dips, "it lands with a small overshoot");
        let picture = plain();
        let settled = frame(&Moment {
            edit: on_block(picture, UPLOAD, MOVED, SELECTED_LIFT, false),
            ..Moment::of(picture)
        });
        let after = frame(&Moment {
            edit: on_block(
                picture,
                UPLOAD,
                MOVED,
                lift_share(false, (None, Some(0.0)), true),
                false,
            ),
            ..Moment::of(picture)
        });
        assert_eq!(format!("{:?}", settled.ops), format!("{:?}", after.ops));
    }

    #[test]
    fn a_selected_feature_is_lit_and_its_keys_stand_next_to_its_name() {
        let picture = plain();
        let g = ground(picture, PAST);
        let before = frame(&Moment::of(picture));
        assert!(!has_rim(&before, g));
        let frame = frame(&Moment {
            edit: selected(picture, PAST),
            ..Moment::of(picture)
        });
        // The picture shows the selection: the ground's edge, the blocks
        // brighter. No box is drawn around the name.
        assert!(has_rim(&frame, g));
        let name = &text_of(&frame, Thing::FeatureName(g))[0];
        assert!(!frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Rect { bounds, .. } if overlap(bounds, &name.1)
        )));
        assert_eq!(name.0, "looking at past scans");
        let beside: Vec<_> = keys(&frame)
            .into_iter()
            .filter(|(key, _)| {
                matches!(
                    key,
                    ActionKey::WalkThis | ActionKey::Rename | ActionKey::Hide
                )
            })
            .collect();
        assert_eq!(
            beside.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            [ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide]
        );
        // Their buttons sit on the name's line, right of it, one after the
        // other: "how it works" in words, rename and hide as marks.
        let middle = name.1.origin.y + name.1.size.height / 2.0;
        let mut x = name.1.origin.x + name.1.size.width;
        for (key, words) in [
            (ActionKey::WalkThis, Some("How it works")),
            (ActionKey::Rename, None),
            (ActionKey::Hide, None),
        ] {
            let said = text_of(&frame, Thing::KeyWords(key));
            assert_eq!(said.first().map(|said| said.0.as_str()), words);
            let button = button_of(&frame, key).expect("the button is drawn");
            let own = button.origin.y + (button.size.height - 2.0) / 2.0;
            assert!((own - middle).abs() < 0.5, "{key:?} is on the name's line");
            assert!(button.origin.x > x, "{key:?} comes after");
            x = button.origin.x + button.size.width;
        }
        // The walk key left the bottom row; `E` stays.
        let row: Vec<ActionKey> = keys(&frame).into_iter().map(|(key, _)| key).collect();
        assert!(!row.contains(&ActionKey::Walk));
        assert!(row.contains(&ActionKey::Exact));
        // The buttons cover no block and stay in the window.
        let tops = block_tops(&frame);
        for key in [ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide] {
            let said = button_of(&frame, key).expect("the button is drawn");
            assert!(said.origin.x + said.size.width < ROOM.0);
            for top in &tops {
                assert!(!overlap(&said, top), "{key:?} covers a block");
            }
        }
    }

    #[test]
    fn every_feature_can_be_selected_with_its_keys_in_the_window() {
        let picture = plain();
        let f = features(picture);
        for shown in shown(&f.scene, &f.said) {
            let frame = frame(&Moment {
                edit: selected(picture, &shown.key),
                ..Moment::of(picture)
            });
            let tops = block_tops(&frame);
            for key in [ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide] {
                let said = button_of(&frame, key).expect("the keys are drawn");
                assert!(said.origin.x + said.size.width < ROOM.0, "{}", shown.key);
                for top in &tops {
                    assert!(!overlap(&said, top), "{} {key:?} covers a block", shown.key);
                }
            }
        }
    }

    #[test]
    fn areas_of_a_project_with_no_server_work_the_same() {
        for name in ["typescript", "rust", "eight"] {
            let (_, picture) = sample::areas(name);
            let f = features(&picture);
            let all = shown(&f.scene, &f.said);
            assert!(!all.is_empty(), "{name}");
            for feature in &all {
                let g = ground(&picture, &feature.key);
                let frame = frame(&Moment {
                    edit: selected(&picture, &feature.key),
                    ..Moment::of(&picture)
                });
                assert!(has_rim(&frame, g), "{name} {}", feature.key);
                let tops = block_tops(&frame);
                for key in [ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide] {
                    let said = button_of(&frame, key).expect("the keys are drawn");
                    assert!(said.origin.x + said.size.width < ROOM.0, "{name}");
                    for top in &tops {
                        assert!(!overlap(&said, top), "{name} {} {key:?}", feature.key);
                    }
                }
                let typed = frame_typed(&picture, g);
                assert_eq!(text_of(&typed, Thing::FeatureName(g))[0].0, "a new name");
            }
        }
    }

    fn frame_typed(picture: &PartsPicture, g: usize) -> Frame {
        frame(&Moment {
            edit: Some(EditView {
                ground: g,
                typing: Some("a new name"),
                refused: None,
                block: None,
                lift: 0.0,
                carrying: false,
            }),
            ..Moment::of(picture)
        })
    }

    #[test]
    fn a_typed_name_lies_where_the_name_was_with_a_cursor() {
        let picture = plain();
        let g = ground(picture, PAST);
        let plain_frame = frame(&Moment::of(picture));
        let was = &text_of(&plain_frame, Thing::FeatureName(g))[0];
        let frame = frame(&Moment {
            edit: Some(EditView {
                ground: g,
                typing: Some("old scans"),
                refused: None,
                block: None,
                lift: 0.0,
                carrying: false,
            }),
            ..Moment::of(picture)
        });
        let now = &text_of(&frame, Thing::FeatureName(g))[0];
        assert_eq!(now.0, "old scans");
        assert_eq!(now.1.origin, was.1.origin);
        assert_eq!((now.2, now.3), (was.2, was.3), "same size and weight");
        let caret = frame
            .ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Rect {
                    bounds,
                    what: Thing::Caret,
                    ..
                } => Some(*bounds),
                _ => None,
            })
            .expect("a cursor");
        let end = now.1.origin.x + now.1.size.width;
        assert!(caret.origin.x >= end && caret.origin.x < end + 6.0);
        let beside: Vec<ActionKey> = keys(&frame)
            .into_iter()
            .map(|(key, _)| key)
            .filter(|key| !matches!(key, ActionKey::Exact))
            .collect();
        assert_eq!(beside, [ActionKey::KeepName, ActionKey::PutBack]);
        assert_eq!(
            text_of(&frame, Thing::KeyWords(ActionKey::KeepName))[0].0,
            "Keep this name"
        );
        assert_eq!(
            text_of(&frame, Thing::KeyWords(ActionKey::PutBack))[0].0,
            "Cancel"
        );
    }

    #[test]
    fn a_refused_name_says_why_next_to_it() {
        let picture = plain();
        let g = ground(picture, UPLOAD);
        let sentence = "another feature is already called looking at past scans";
        let frame = frame(&Moment {
            edit: Some(EditView {
                ground: g,
                typing: Some("looking at past scans"),
                refused: Some(sentence),
                block: None,
                lift: 0.0,
                carrying: false,
            }),
            ..Moment::of(picture)
        });
        let name = &text_of(&frame, Thing::FeatureName(g))[0];
        let said = text_of(&frame, Thing::Refused);
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].0, sentence);
        assert!(!said[0].0.contains(':'));
        assert!(said[0].1.origin.x > name.1.origin.x + name.1.size.width);
        let middle = |b: &Bounds<f32>| b.origin.y + b.size.height / 2.0;
        assert!((middle(&said[0].1) - middle(&name.1)).abs() < 0.5);
        assert!(!keys(&frame)
            .iter()
            .any(|(key, _)| *key == ActionKey::KeepName));
    }

    #[test]
    fn a_refused_hide_says_why_next_to_the_name_in_place_of_its_keys() {
        let picture = plain();
        let g = ground(picture, UPLOAD);
        let frame = frame(&Moment {
            edit: Some(EditView {
                refused: Some(LAST_FEATURE),
                ..selected(picture, UPLOAD).unwrap()
            }),
            ..Moment::of(picture)
        });
        let name = &text_of(&frame, Thing::FeatureName(g))[0];
        let said = text_of(&frame, Thing::Refused);
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].0, LAST_FEATURE);
        assert!(said[0].1.origin.x > name.1.origin.x + name.1.size.width);
        assert!(!keys(&frame)
            .iter()
            .any(|(key, _)| matches!(key, ActionKey::Hide | ActionKey::Rename)));
    }

    #[test]
    fn a_refused_move_says_why_next_to_the_block() {
        let picture = plain();
        let f = features(picture);
        let at = block_of(&f.scene, &f.said, UPLOAD, MOVED).unwrap();
        let sentence = "the map is not yours, so und does not change it";
        let lift = crate::canvas::parts::SELECTED_LIFT;
        let edit = on_block(picture, UPLOAD, MOVED, lift, false).map(|edit| EditView {
            refused: Some(sentence),
            ..edit
        });
        let frame = frame(&Moment {
            edit,
            ..Moment::of(picture)
        });
        let block = block_box(&frame, at);
        let said = text_of(&frame, Thing::Refused);
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].0, sentence);
        // On the block's right, at its height.
        assert!(said[0].1.origin.x > block.origin.x + block.size.width);
        let middle = said[0].1.origin.y + said[0].1.size.height / 2.0;
        assert!(
            middle > block.origin.y - 60.0 && middle < block.origin.y + block.size.height + 60.0
        );
        assert!(button_of(&frame, ActionKey::Move).is_none());
    }

    #[test]
    fn right_after_a_feature_was_hidden_a_line_says_so_and_a_button_shows_it_again() {
        let picture = hidden();
        let plain_frame = frame(&Moment::of(picture));
        assert!(!keys(&plain_frame)
            .iter()
            .any(|(key, _)| *key == ActionKey::ShowAgain));
        let frame = frame(&Moment {
            hid: Some("looking at past scans"),
            ..Moment::of(picture)
        });
        assert!(keys(&frame)
            .iter()
            .any(|(key, _)| *key == ActionKey::ShowAgain));
        let line: Vec<String> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        let said = line.join(" ");
        assert!(said.contains("you hid looking at past scans."), "{said}");
    }

    #[test]
    fn a_name_the_person_gave_is_in_the_accent_color_and_shows_no_agent_hint() {
        let picture = renamed();
        let still = frame(&Moment::of(picture));
        let given = &text_of(&still, Thing::FeatureName(ground(picture, UPLOAD)))[0];
        assert_eq!(given.0, "sending a video in");
        assert_eq!(given.4, colors().accent);
        let other = &text_of(&still, Thing::FeatureName(ground(picture, PAST)))[0];
        assert_eq!(other.4, colors().text);
        assert!(text_of(&still, Thing::Mark).is_empty(), "no mark line");

        // Pointing at each name: the agent's name says who wrote it and
        // when; the person's says nothing about the agent.
        let made_at = features(picture)
            .said
            .explained
            .features
            .iter()
            .map(|feature| feature.made_at)
            .max()
            .unwrap();
        let hint_over = |key: &str| {
            let name = &text_of(&still, Thing::FeatureName(ground(picture, key)))[0];
            let mut moment = Moment::of(picture);
            moment.pointer = Some(gpui::point(name.1.origin.x + 4.0, name.1.origin.y + 4.0));
            moment.now_ms = made_at + 2 * 3_600_000 + 60_000;
            let hinted = frame(&moment);
            let hint = text_of(&hinted, Thing::PointerHint);
            let names: Vec<Bounds<f32>> = hinted
                .ops
                .iter()
                .filter(|op| {
                    matches!(
                        op.what(),
                        Thing::FeatureName(_) | Thing::GroundName(_) | Thing::BlockName(_)
                    )
                })
                .filter_map(|op| crate::canvas::parts_frame::op_bounds(op, measure()))
                .collect();
            for line in &hint {
                assert!(
                    !names
                        .iter()
                        .any(|b| crate::canvas::parts_frame::overlaps(b, &line.1, 0.0)),
                    "{} covers a name",
                    line.0
                );
            }
            hint.into_iter().map(|line| line.0).collect::<Vec<_>>()
        };
        let agents = hint_over(PAST);
        assert!(
            agents.contains(&"written by Claude Code from your code, 2 hours ago".to_string()),
            "{agents:?}"
        );
        let persons = hint_over(UPLOAD);
        assert!(
            !persons.iter().any(|line| line.contains("written by")),
            "{persons:?}"
        );
    }

    #[test]
    fn the_headline_and_the_warnings_say_who_wrote_them_on_hover_only() {
        let picture = plain();
        let still = frame(&Moment::of(picture));
        assert!(text_of(&still, Thing::Mark).is_empty(), "no mark line");
        assert!(text_of(&still, Thing::PointerHint).is_empty());
        let made_at = features(picture)
            .said
            .explained
            .features
            .iter()
            .map(|feature| feature.made_at)
            .max()
            .unwrap();
        let over = |what: Thing| {
            let (_, bounds, ..) = text_of(&still, what).into_iter().next()?;
            let mut moment = Moment::of(picture);
            moment.pointer = Some(gpui::point(bounds.origin.x + 4.0, bounds.origin.y + 4.0));
            moment.now_ms = made_at + 5 * 60_000;
            let hint: Vec<String> = text_of(&frame(&moment), Thing::PointerHint)
                .into_iter()
                .map(|line| line.0)
                .collect();
            Some(hint)
        };
        let wrote = vec!["written by Claude Code from your code, 5 minutes ago".to_string()];
        assert_eq!(over(Thing::TopLine), Some(wrote.clone()), "the headline");
        let warning = Thing::Note(crate::canvas::parts_frame::NoteKind::Said(0));
        assert_eq!(over(warning), Some(wrote), "the first warning");
    }

    #[test]
    fn how_long_ago_reads_in_plain_words() {
        use crate::canvas::parts_frame::ago;
        assert_eq!(ago(20_000), "a moment ago");
        assert_eq!(ago(60_000), "1 minute ago");
        assert_eq!(ago(2 * 3_600_000 + 59 * 60_000), "2 hours ago");
        assert_eq!(ago(26 * 3_600_000), "1 day ago");
        assert_eq!(ago(-5), "a moment ago", "a clock that went back");
    }

    #[test]
    fn a_name_and_a_hidden_feature_stay_when_the_agent_answers_again() {
        let picture = hidden();
        let f = features(picture);
        let shown: Vec<String> = shown(&f.scene, &f.said)
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(shown, ["sending a video in", "keeping scans on the server"]);
        assert!(f.said.explained.hidden.iter().any(|h| h.key == PAST));
        let frame = frame(&Moment::of(picture));
        let names: Vec<String> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    what: Thing::FeatureName(_),
                    ..
                } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(names.contains(&"sending a video in".to_string()));
        assert!(!names.contains(&"looking at past scans".to_string()));
    }

    #[test]
    fn with_less_motion_the_frame_after_h_is_the_settled_frame() {
        let old = plain();
        let new = hidden();
        let settled = frame(&Moment::of(new));
        let after = frame(&Moment {
            closing: Some((old, 0.0)),
            ..Moment::of(new)
        });
        let shapes = |frame: &Frame| -> Vec<String> {
            frame.ops.iter().map(|op| format!("{op:?}")).collect()
        };
        assert_eq!(shapes(&after), shapes(&settled));
        let sinking = frame(&Moment {
            hiding: Some((ground(old, PAST), 0.5)),
            ..Moment::of(old)
        });
        assert_eq!(shapes(&sinking), shapes(&frame(&Moment::of(old))));
    }

    #[test]
    fn with_motion_the_feature_sinks_and_the_others_close_up() {
        let old = plain();
        let g = ground(old, PAST);
        let moving = |share: f32| {
            frame(&Moment {
                hiding: Some((g, share)),
                reduce_motion: false,
                ..Moment::of(old)
            })
        };
        let name_at = |frame: &Frame, g: usize| text_of(frame, Thing::FeatureName(g))[0].1.origin;
        let (start, half) = (moving(0.0), moving(0.5));
        assert!(name_at(&half, g).y > name_at(&start, g).y, "it sinks");
        let alpha = |frame: &Frame| text_of(frame, Thing::FeatureName(g))[0].4.a;
        assert!(alpha(&half) < alpha(&start), "it fades");
        let other = ground(old, UPLOAD);
        assert_eq!(name_at(&half, other), name_at(&start, other));

        let new = renamed_then_hidden();
        let kept = ground(new, "keeping-scans-on-the-server");
        let closing = |share: f32| {
            frame(&Moment {
                closing: Some((old, share)),
                reduce_motion: false,
                ..Moment::of(new)
            })
        };
        let (from, done) = (closing(0.0), closing(1.0));
        assert_ne!(
            name_at(&from, kept),
            name_at(&done, kept),
            "it comes from its old place"
        );
        assert_eq!(
            name_at(&done, kept),
            name_at(&frame(&Moment::of(new)), kept)
        );
    }

    fn renamed_then_hidden() -> &'static PartsPicture {
        hidden()
    }

    // -----------------------------------------------------------------
    // Check pictures and the clip
    // -----------------------------------------------------------------

    fn out(name: &str) -> Option<PathBuf> {
        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return None;
        };
        let folder = PathBuf::from(out).join(name);
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Some(folder)
    }

    fn write(folder: &Path, name: &str, frame: &Frame) {
        let svg = to_svg(&frame.ops, ROOM.0, ROOM.1, colors().canvas, &fonts_folder());
        std::fs::write(folder.join(format!("{name}.svg")), svg).unwrap();
    }

    /// `UND_PARTS_OUT=<folder> cargo test -p und-app-gpui
    /// parts_edit_writes_the_move -- --ignored` writes the check pictures
    /// of carrying a block into `UND_PARTS_OUT/move`.
    #[test]
    #[ignore]
    fn parts_edit_writes_the_move() {
        use crate::canvas::parts::{held_share, lift_share, LAND_LEN, SELECTED_LIFT};
        let Some(folder) = out("move") else {
            return;
        };
        let landing = lift_share(false, (None, Some(LAND_LEN.as_secs_f32() * 0.45)), false);
        let held_landing = held_share(false, (None, Some(LAND_LEN.as_secs_f32() * 0.45)), false);
        let pictures = carry_pictures();
        for (name, picture, key, edit) in [
            ("selected-feature", plain(), UPLOAD, None),
            (
                "selected-block",
                plain(),
                UPLOAD,
                Some((SELECTED_LIFT, false)),
            ),
            ("lifted", plain(), UPLOAD, Some((1.0, true))),
            ("over-past", carried(), PAST, Some((1.0, true))),
            ("over-last", carried_last(), KEEP, Some((1.0, true))),
            ("landing", moved_now(), PAST, Some((landing, false))),
            ("landed", moved_now(), PAST, Some((SELECTED_LIFT, false))),
        ] {
            let edit = match edit {
                Some((lift, carrying)) => on_block(picture, key, MOVED, lift, carrying),
                None => selected(picture, key),
            };
            // The view holds still from the lift to the landing.
            let held = match name {
                "lifted" | "over-past" | "over-last" => Some(1.0),
                "landing" => Some(held_landing),
                _ => None,
            };
            let moment = Moment {
                edit,
                held: held.map(|share| (pictures.as_slice(), share)),
                ..Moment::of(picture)
            };
            write(&folder, name, &frame(&moment));
        }
        // A project with no server, laid out as areas.
        let (picture, id, _, to) = carried_on_areas("typescript");
        let moment = Moment {
            edit: on_block(&picture, &to, &id, 1.0, true),
            ..Moment::of(&picture)
        };
        write(&folder, "areas", &frame(&moment));
    }

    /// `UND_PARTS_OUT=<folder> cargo test -p und-app-gpui
    /// parts_edit_writes_the_crowded_carries -- --ignored` writes each
    /// carry whose keys find no place with full room into
    /// `UND_PARTS_OUT/carry-cases`, named after the function and feature.
    #[test]
    #[ignore]
    fn parts_edit_writes_the_crowded_carries() {
        let Some(folder) = out("carry-cases") else {
            return;
        };
        let mut carries = sample::explained_with(
            "edit-every-carry",
            |_| {},
            |index, root, picture| every_carry(index, root, picture, "scan-videos"),
        )
        .2;
        for name in ["typescript", "rust"] {
            carries.extend(
                sample::areas_made(
                    name,
                    |_| {},
                    |index, root, picture| every_carry(index, root, picture, name),
                )
                .2,
            );
        }
        for (picture, id, to) in &carries {
            let (covered, crowded) = carry_faults(picture, id, to, EDGE_ROOM);
            if covered.is_empty() && crowded.is_empty() {
                continue;
            }
            let moment = Moment {
                edit: on_block(picture, to, id, 1.0, true),
                ..Moment::of(picture)
            };
            let name: String = format!("{id}-over-{to}")
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            write(&folder, &name, &frame(&moment));
        }
    }

    /// `UND_PARTS_OUT=<folder> cargo test -p und-app-gpui
    /// parts_edit_writes_the_move_clip -- --ignored` writes the frames of
    /// `move.mp4` into `UND_PARTS_OUT/move-frames`: `Tab`, the arrows to
    /// `uploadVideo`, `Space`, `↓` twice, `↑`, `Enter`.
    #[test]
    #[ignore]
    fn parts_edit_writes_the_move_clip() {
        use crate::canvas::parts::{held_share, lift_share, CLOSE_LEN, SELECTED_LIFT};
        let Some(folder) = out("move-frames") else {
            return;
        };
        const FPS: f32 = 30.0;
        let start = plain();
        let f = features(start);
        let blocks = shown(&f.scene, &f.said)
            .into_iter()
            .find(|s| s.key == UPLOAD)
            .unwrap()
            .blocks;
        let steps = blocks.iter().position(|id| id == MOVED).unwrap() + 1;
        // When each step happens, in seconds.
        let tab = 1.0;
        let arrows: Vec<f32> = (0..steps).map(|n| 2.0 + n as f32 * 0.6).collect();
        let space = arrows.last().unwrap() + 1.2;
        let (down1, down2, up, enter) = (space + 1.2, space + 2.4, space + 3.6, space + 4.8);
        let total = enter + 2.0;
        let close_len = CLOSE_LEN.as_secs_f32();
        let pictures = carry_pictures();

        // The sounds: the same keys through the app's edit code, and its
        // sound for each (`parts::edit_sound`; a move the store kept
        // lands, as `edit_change` plays it), into a track made by the
        // app's sound thread code.
        {
            use crate::sound::{Heard, Moment as Sound, Request, Track};
            let heard = Heard::new();
            let mut track = Track::new();
            let list = shown(&f.scene, &f.said);
            let mut edit = FeatureEdit::default();
            let mut keys = vec![(tab, EditKey::Tab)];
            keys.extend(arrows.iter().map(|&at| (at, EditKey::Right)));
            keys.extend([
                (space, EditKey::Space),
                (down1, EditKey::Down),
                (down2, EditKey::Down),
                (up, EditKey::Up),
                (enter, EditKey::Enter),
            ]);
            for (at, k) in keys {
                let before = edit.clone();
                let answer = key(&mut edit, &list, k);
                crate::canvas::parts::edit_sound(&before, &edit, &answer, k);
                let mut moments = heard.take();
                if matches!(answer, Answer::Change(EditChange::Move { .. })) {
                    moments.push(Sound::Land);
                }
                eprintln!("{at:.2}s {k:?}: {moments:?}");
                for moment in moments {
                    track.ask(at, Request::Play(moment));
                }
            }
            let played: Vec<Sound> = track.log.iter().map(|(_, m)| *m).collect();
            assert!(played.contains(&Sound::Lift) && played.contains(&Sound::Land));
            track.write(&folder.join("sound.wav"), total);
        }
        // The notes glide to new places as in the app.
        let mut memo = crate::canvas::parts::PartsMemo::default();
        for i in 0..(total * FPS) as usize {
            let t = i as f32 / FPS;
            let (picture, over, old, since) = if t >= enter {
                (moved_now(), PAST, None, 0.0)
            } else if t >= up {
                (carried(), PAST, Some(carried_last()), t - up)
            } else if t >= down2 {
                (carried_last(), KEEP, Some(carried()), t - down2)
            } else if t >= down1 {
                (carried(), PAST, Some(start), t - down1)
            } else {
                (start, UPLOAD, None, 0.0)
            };
            let edit = if t < tab {
                None
            } else if t < arrows[0] {
                selected(picture, UPLOAD)
            } else if t < space {
                let n = arrows.iter().filter(|&&at| t >= at).count();
                on_block(picture, UPLOAD, &blocks[n - 1], SELECTED_LIFT, false)
            } else if t < enter {
                let lift = lift_share(true, (Some(t - space), None), false);
                on_block(picture, over, MOVED, lift, true)
            } else {
                let lift = lift_share(false, (None, Some(t - enter)), false);
                on_block(picture, PAST, MOVED, lift, false)
            };
            // The view holds still from the lift until the block is down.
            let held = if t >= enter {
                Some(held_share(false, (None, Some(t - enter)), false))
            } else if t >= space {
                Some(held_share(true, (Some(t - space), None), false))
            } else {
                None
            };
            let moment = Moment {
                picture,
                edit,
                closing: old
                    .filter(|_| since < close_len)
                    .map(|old| (old, since / close_len)),
                held: held.map(|share| (pictures.as_slice(), share)),
                notes_were: memo.follow(),
                t: t + 6.0,
                reduce_motion: false,
                ..Moment::of(picture)
            };
            let drawn = frame(&moment);
            write(&folder, &format!("f{i:04}"), &drawn);
            memo.take_dt(
                drawn.view,
                Vec::new(),
                drawn.notes.clone(),
                gpui::point(0.0, 0.0),
                false,
                ROOM,
                1.0 / FPS,
            );
        }
    }

    /// `UND_PARTS_OUT=<folder> cargo test -p und-app-gpui
    /// parts_edit_writes_the_stills -- --ignored` writes one SVG for each
    /// frame test into `UND_PARTS_OUT/rename`.
    #[test]
    #[ignore]
    fn parts_edit_writes_the_stills() {
        let Some(folder) = out("rename") else {
            return;
        };
        let picture = plain();
        let past = ground(picture, PAST);
        let upload = ground(picture, UPLOAD);
        let typed = |text: &'static str, refused: Option<&'static str>, g: usize| {
            Some(EditView {
                ground: g,
                typing: Some(text),
                refused,
                block: None,
                lift: 0.0,
                carrying: false,
            })
        };
        for (name, moment) in [
            ("plain", Moment::of(picture)),
            (
                "selected",
                Moment {
                    edit: selected(picture, PAST),
                    ..Moment::of(picture)
                },
            ),
            (
                "selected-first",
                Moment {
                    edit: selected(picture, UPLOAD),
                    ..Moment::of(picture)
                },
            ),
            (
                "selected-last",
                Moment {
                    edit: selected(picture, "keeping-scans-on-the-server"),
                    ..Moment::of(picture)
                },
            ),
            (
                "typing",
                Moment {
                    edit: typed("old scans", None, past),
                    ..Moment::of(picture)
                },
            ),
            (
                "refused",
                Moment {
                    edit: typed(
                        "looking at past scans",
                        Some("another feature is already called looking at past scans"),
                        upload,
                    ),
                    ..Moment::of(picture)
                },
            ),
            ("renamed", Moment::of(renamed())),
            (
                "sinking",
                Moment {
                    hiding: Some((past, 0.5)),
                    reduce_motion: false,
                    ..Moment::of(picture)
                },
            ),
            ("hidden", Moment::of(hidden())),
        ] {
            write(&folder, name, &frame(&moment));
        }
        // Areas of a project with no server: each one's last feature.
        for name in ["typescript", "rust"] {
            let (_, picture) = sample::areas(name);
            let f = features(&picture);
            let last = shown(&f.scene, &f.said).pop().unwrap();
            let moment = Moment {
                edit: selected(&picture, &last.key),
                ..Moment::of(&picture)
            };
            write(&folder, &format!("areas-{name}"), &frame(&moment));
        }
    }

    /// `UND_PARTS_OUT=<folder> cargo test -p und-app-gpui
    /// parts_edit_writes_the_clip -- --ignored` writes one SVG a frame,
    /// at 30 frames a second, into `UND_PARTS_OUT/rename-frames`: `Tab`
    /// selects the features one by one, `R` and a new name for the first,
    /// `Enter` keeps it, then `H` hides "looking at past scans" and the
    /// others close up.
    #[test]
    #[ignore]
    fn parts_edit_writes_the_clip() {
        let Some(folder) = out("rename-frames") else {
            return;
        };
        const FPS: f32 = 30.0;
        let before = plain();
        let after = renamed();
        let last = hidden();
        let new_name = "sending a video in";
        // When each step happens, in seconds.
        let (tab1, tab2, tab3, back, rename, typed_from, enter, select_past, hide) =
            (1.0, 2.0, 3.0, 4.0, 5.2, 5.8, 8.2, 9.4, 10.6);
        let total = 13.0;
        let hide_len = crate::canvas::parts::HIDE_LEN.as_secs_f32();
        let close_len = crate::canvas::parts::CLOSE_LEN.as_secs_f32();
        for i in 0..(total * FPS) as usize {
            let t = i as f32 / FPS;
            let picture = if t >= hide + hide_len {
                last
            } else if t >= enter {
                after
            } else {
                before
            };
            let typed_len = (((t - typed_from) * 9.0).max(0.0) as usize).min(new_name.len());
            let edit = if t < tab1 {
                None
            } else if t < tab2 {
                selected(picture, UPLOAD)
            } else if t < tab3 {
                selected(picture, PAST)
            } else if t < back {
                selected(picture, "keeping-scans-on-the-server")
            } else if t < rename {
                selected(picture, UPLOAD)
            } else if t < enter {
                Some(EditView {
                    ground: ground(picture, UPLOAD),
                    typing: Some(if t < typed_from {
                        "uploading a video"
                    } else {
                        &new_name[..typed_len]
                    }),
                    refused: None,
                    block: None,
                    lift: 0.0,
                    carrying: false,
                })
            } else if t < select_past {
                selected(picture, UPLOAD)
            } else if t < hide {
                selected(picture, PAST)
            } else {
                // `H` moved the selection on to the next feature.
                selected(picture, "keeping-scans-on-the-server")
            };
            let moment = Moment {
                picture,
                edit,
                hiding: (t >= hide && t < hide + hide_len)
                    .then(|| (ground(before, PAST), (t - hide) / hide_len)),
                hid: None,
                closing: (t >= hide + hide_len && t < hide + hide_len + close_len)
                    .then(|| (after, (t - hide - hide_len) / close_len)),
                held: None,
                notes_were: [None; 3],
                t: t + 6.0,
                reduce_motion: false,
                room: ROOM,
                pointer: None,
                hover_feature: None,
                hover_morph: None,
                now_ms: 0,
            };
            write(&folder, &format!("f{i:04}"), &frame(&moment));
        }
    }
}
