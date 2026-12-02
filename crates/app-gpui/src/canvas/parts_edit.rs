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
//! Everything here works on the feature's key and on the ground the scene
//! gives the feature, never on strip positions, so the islands and the
//! building need nothing of their own.

use und_core::explain::Explained;
use und_core::layout_parts::PartsScene;

/// A key of the picture by feature, as the app hands it over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Tab,
    ShiftTab,
    Enter,
    Esc,
    Space,
    Backspace,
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
}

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
    /// The store's sentence for a refused name, shown until the next key.
    pub refused: Option<String>,
}

/// One shown feature, for `Tab`: its key and the name it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub key: String,
    pub name: String,
}

/// The features on the picture, in the order of the recipe, then any
/// other feature the scene shows.
pub fn shown(scene: &PartsScene, explained: &Explained) -> Vec<Shown> {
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
        })
        .collect()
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
        self.selected = Some(feature.key.clone());
        self.typing = None;
        self.refused = None;
        true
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
        if let Some(key) = &self.selected {
            if !shown.iter().any(|s| &s.key == key) {
                *self = FeatureEdit::default();
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn three() -> Vec<Shown> {
        ["browse", "upload", "delete"]
            .into_iter()
            .map(|key| Shown {
                key: key.to_string(),
                name: format!("{key} Scans"),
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
        let one = &shown[..1];
        let mut edit = FeatureEdit::default();
        key(&mut edit, one, EditKey::Tab);
        key(&mut edit, one, EditKey::Char('h'));
        assert_eq!(edit.selected, None);
    }

    #[test]
    fn a_selection_that_is_gone_is_dropped() {
        let shown = three();
        let mut edit = FeatureEdit {
            selected: Some("gone".to_string()),
            typing: None,
            refused: None,
        };
        edit.keep_to(&shown);
        assert_eq!(edit, FeatureEdit::default());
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
        closing: Option<(&'a PartsPicture, f32)>,
        t: f32,
        reduce_motion: bool,
    }

    impl<'a> Moment<'a> {
        fn of(picture: &'a PartsPicture) -> Self {
            Moment {
                picture,
                edit: None,
                hiding: None,
                closing: None,
                t: 30.0,
                reduce_motion: true,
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
                size: ROOM,
                t: m.t,
                reduce_motion: m.reduce_motion,
                pointer: None,
                press: None,
                follow: [None; 3],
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
                    closing: m.closing.map(|(old, share)| {
                        let old = features(old);
                        (&old.scene, &old.said.explained, share)
                    }),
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
                DrawOp::Key {
                    origin,
                    what: Thing::Key(key),
                    ..
                } => Some((*key, *origin)),
                _ => None,
            })
            .collect()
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
        // Their words come in reading order, one after the other, in plain
        // lowercase words: on the name's line where it has room, else on
        // the name's side or in the key row (`beside_name_ops`).
        let mut last: Option<Bounds<f32>> = None;
        for (key, words) in [
            (ActionKey::WalkThis, "walk me through it"),
            (ActionKey::Rename, "rename it"),
            (ActionKey::Hide, "hide it"),
        ] {
            let said = &text_of(&frame, Thing::KeyWords(key))[0];
            assert_eq!(said.0, words);
            if let Some(last) = last {
                let same_line = (said.1.origin.y - last.origin.y).abs() < 0.5;
                assert!(
                    (same_line && said.1.origin.x > last.origin.x + last.size.width)
                        || said.1.origin.y > last.origin.y + 0.5,
                    "{words} comes after"
                );
            }
            last = Some(said.1);
        }
        // The walk key left the bottom row; `E` stays.
        let row: Vec<ActionKey> = keys(&frame).into_iter().map(|(key, _)| key).collect();
        assert!(!row.contains(&ActionKey::Walk));
        assert!(row.contains(&ActionKey::Exact));
        // The keys' words cover no block and stay in the window.
        let tops = block_tops(&frame);
        for key in [ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide] {
            let said = &text_of(&frame, Thing::KeyWords(key))[0].1;
            assert!(said.origin.x + said.size.width < ROOM.0);
            for top in &tops {
                assert!(!overlap(said, top), "{key:?} covers a block");
            }
        }
    }

    #[test]
    fn every_feature_can_be_selected_with_its_keys_in_the_window() {
        let picture = plain();
        let f = features(picture);
        for shown in shown(&f.scene, &f.said.explained) {
            let frame = frame(&Moment {
                edit: selected(picture, &shown.key),
                ..Moment::of(picture)
            });
            let tops = block_tops(&frame);
            for key in [ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide] {
                let said = text_of(&frame, Thing::KeyWords(key));
                let said = &said.first().expect("the keys are drawn").1;
                assert!(said.origin.x + said.size.width < ROOM.0, "{}", shown.key);
                for top in &tops {
                    assert!(!overlap(said, top), "{} {key:?} covers a block", shown.key);
                }
            }
        }
    }

    #[test]
    fn areas_of_a_project_with_no_server_work_the_same() {
        for name in ["typescript", "rust", "eight"] {
            let (_, picture) = sample::areas(name);
            let f = features(&picture);
            let all = shown(&f.scene, &f.said.explained);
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
                    let said = text_of(&frame, Thing::KeyWords(key));
                    let said = &said.first().expect("the keys are drawn").1;
                    assert!(said.origin.x + said.size.width < ROOM.0, "{name}");
                    for top in &tops {
                        assert!(!overlap(said, top), "{name} {} {key:?}", feature.key);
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
        assert_eq!(beside, [ActionKey::KeepName]);
        assert_eq!(
            text_of(&frame, Thing::KeyWords(ActionKey::KeepName))[0].0,
            "keep this name"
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
    fn a_name_the_person_gave_is_in_the_accent_color_and_the_mark_leaves_it_out() {
        let picture = renamed();
        let frame = frame(&Moment::of(picture));
        let given = &text_of(&frame, Thing::FeatureName(ground(picture, UPLOAD)))[0];
        assert_eq!(given.0, "sending a video in");
        assert_eq!(given.4, colors().accent);
        let other = &text_of(&frame, Thing::FeatureName(ground(picture, PAST)))[0];
        assert_eq!(other.4, colors().text);
        let mark: Vec<String> = text_of(&frame, Thing::Mark)
            .into_iter()
            .map(|t| t.0)
            .collect();
        assert_eq!(
            mark.join(" "),
            "Claude Code wrote this except the name you gave"
        );
        let plain_mark: Vec<String> = text_of(&frame_of_plain(), Thing::Mark)
            .into_iter()
            .map(|t| t.0)
            .collect();
        assert_eq!(plain_mark.join(" "), "Claude Code wrote this");
    }

    fn frame_of_plain() -> Frame {
        frame(&Moment::of(plain()))
    }

    #[test]
    fn a_name_and_a_hidden_feature_stay_when_the_agent_answers_again() {
        let picture = hidden();
        let f = features(picture);
        let shown: Vec<String> = shown(&f.scene, &f.said.explained)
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
            let last = shown(&f.scene, &f.said.explained).pop().unwrap();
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
                closing: (t >= hide + hide_len && t < hide + hide_len + close_len)
                    .then(|| (after, (t - hide - hide_len) / close_len)),
                t: t + 6.0,
                reduce_motion: false,
            };
            write(&folder, &format!("f{i:04}"), &frame(&moment));
        }
    }
}
