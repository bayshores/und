//! The person's own edits of what the agent explained, from the terminal:
//! rename, hide, show, move a function, choose the look and the words.
//! They go through the same `Store` functions as the app's, and the
//! agent's next answer does not undo them. Each flag prints one sentence
//! of what changed. `und explain` without a flag lists the edits.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use clap::Args;
use serde_json::{json, Value};
use und_core::explain::{Arrangement, Ways, Words};
use und_core::store::Store;

use super::shown;

/// The flags that edit. Each one stores a change and prints a sentence;
/// they can be given together and are applied in the order below.
#[derive(Args, Debug, Default)]
pub struct Edits {
    /// Give a feature your own name: --rename <key> "<name>". An empty
    /// name brings back the name the agent gave.
    #[arg(
        long,
        num_args = 2,
        value_names = ["KEY", "NAME"],
        conflicts_with_all = ["run", "update", "task", "answer", "agents", "json"]
    )]
    pub rename: Option<Vec<String>>,
    /// Hide a feature, by its key. It stays stored.
    #[arg(
        long,
        value_name = "KEY",
        conflicts_with_all = ["run", "update", "task", "answer", "agents", "json"]
    )]
    pub hide: Option<String>,
    /// Show a hidden feature again, by its key.
    #[arg(
        long = "show",
        value_name = "KEY",
        conflicts_with_all = ["run", "update", "task", "answer", "agents", "json"]
    )]
    pub show_feature: Option<String>,
    /// Move a function to another feature: --move <function id> --to <key>.
    /// The function id is written like `src/client.ts#getJson`.
    #[arg(
        long = "move",
        value_name = "FUNCTION",
        requires = "to",
        conflicts_with_all = ["run", "update", "task", "answer", "agents", "json"]
    )]
    pub move_function: Option<String>,
    /// The feature that --move moves the function to, by its key.
    #[arg(long, value_name = "KEY", requires = "move_function")]
    pub to: Option<String>,
    /// Choose how the map is drawn: strips (rows of features), islands (one
    /// island per feature) or building (one floor per feature).
    #[arg(
        long,
        value_name = "LOOK",
        conflicts_with_all = ["run", "update", "task", "answer", "agents", "json"]
    )]
    pub look: Option<String>,
    /// Choose how the agent writes the next time you run it: plain
    /// (everyday words) or programmer (technical words). Features already
    /// stored keep their words.
    #[arg(
        long,
        value_name = "WORDS",
        conflicts_with_all = ["run", "update", "task", "answer", "agents", "json"]
    )]
    pub words: Option<String>,
}

impl Edits {
    /// True when at least one edit was asked for.
    pub fn any(&self) -> bool {
        self.rename.is_some()
            || self.hide.is_some()
            || self.show_feature.is_some()
            || self.move_function.is_some()
            || self.look.is_some()
            || self.words.is_some()
    }
}

/// The looks, in the order they are named to the person.
const LOOKS: [Arrangement; 3] = [
    Arrangement::Strips,
    Arrangement::Islands,
    Arrangement::Building,
];

/// A refusal of the store, printable on one line.
fn refused(error: anyhow::Error) -> anyhow::Error {
    anyhow!("{}", shown(&format!("{error:#}")))
}

/// What a feature is called now, for a sentence. The key when the feature
/// cannot be read.
fn name_of(store: &Store, key: &str) -> Result<String> {
    Ok(store
        .features()?
        .into_iter()
        .find(|feature| feature.key == key)
        .map_or_else(|| key.to_string(), |feature| feature.name))
}

/// `und explain --rename ... --hide ... --show ... --move ... --look ...
/// --words ...`: stores each edit and prints one sentence for it. The
/// first refused edit ends the command; the edits before it stay.
pub fn apply(db_path: &Path, edits: &Edits) -> Result<()> {
    let store = Store::open(db_path)?;
    if let Some([key, name]) = edits.rename.as_deref() {
        store.rename_feature(key, Some(name)).map_err(refused)?;
        let now = shown(&name_of(&store, key)?);
        if name.trim().is_empty() {
            println!(
                "{} has the name the agent gave it again: {now}.",
                shown(key)
            );
        } else {
            println!("You renamed {} to {now}.", shown(key));
        }
    }
    if let Some(key) = &edits.hide {
        store.hide_feature(key, true).map_err(refused)?;
        println!(
            "You hid {}, so und does not show it.",
            shown(&name_of(&store, key)?)
        );
    }
    if let Some(key) = &edits.show_feature {
        // The store lets any key be shown again; a key that is not stored
        // is the person's typing mistake, so it is said.
        if !store.features()?.iter().any(|feature| &feature.key == key) {
            bail!("there is no feature with the key {}", shown(key));
        }
        store.hide_feature(key, false).map_err(refused)?;
        println!("{} is shown again.", shown(&name_of(&store, key)?));
    }
    if let (Some(function), Some(to)) = (&edits.move_function, &edits.to) {
        store.move_function(function, to).map_err(refused)?;
        println!(
            "You moved {} to {}.",
            shown(function),
            shown(&name_of(&store, to)?)
        );
    }
    if let Some(look) = &edits.look {
        let Some(look) = LOOKS.into_iter().find(|known| known.as_str() == look) else {
            bail!(
                "\"{}\" is not a look. Use strips, islands or building.",
                shown(look)
            );
        };
        let mut chosen = store.recipe_edits().map_err(refused)?;
        chosen.arrangement = Some(look);
        store.set_recipe_edits(&chosen).map_err(refused)?;
        println!("You chose the {} look.", look.as_str());
    }
    if let Some(words) = &edits.words {
        let Some(words) = Words::from_name(words) else {
            bail!(
                "\"{}\" is not a kind of words. Use plain or programmer.",
                shown(words)
            );
        };
        store.set_words(words).map_err(refused)?;
        println!(
            "You chose {} words for the next questions to the agent. Features already stored keep their words.",
            words.as_str()
        );
    }
    Ok(())
}

/// What the person changed, as facts, for `--json` and for the sentences
/// of `print`.
struct Changes {
    /// (key, the person's name)
    renamed: Vec<(String, String)>,
    /// Keys.
    hidden: Vec<String>,
    /// (function id, name of the feature it was moved to)
    moved: Vec<(String, String)>,
    arrangement: Option<Arrangement>,
    order: Option<Vec<String>>,
    lead: Option<String>,
    ways: Option<Ways>,
    words: Words,
}

fn changes(store: &Store) -> Result<Changes> {
    let features = store.features()?;
    let edited = |feature: &und_core::explain::Feature, field: &str| {
        feature.edited.iter().any(|edited| edited == field)
    };
    let recipe = store.recipe_edits()?;
    let moved = store
        .function_moves()?
        .into_iter()
        .map(|(function, key)| {
            let name = features
                .iter()
                .find(|feature| feature.key == key)
                .map_or(key, |feature| feature.name.clone());
            (function, name)
        })
        .collect();
    Ok(Changes {
        renamed: features
            .iter()
            .filter(|feature| edited(feature, "name"))
            .map(|feature| (feature.key.clone(), feature.name.clone()))
            .collect(),
        hidden: features
            .iter()
            .filter(|feature| feature.hidden)
            .map(|feature| feature.key.clone())
            .collect(),
        moved,
        arrangement: recipe.arrangement,
        order: recipe.order,
        lead: recipe.lead,
        ways: recipe.ways,
        words: store.words()?,
    })
}

/// The edits as the `edits` part of `und explain --json`.
pub fn facts(db_path: &Path) -> Result<Value> {
    let changes = changes(&Store::open(db_path)?)?;
    Ok(json!({
        "renamed": changes.renamed.iter()
            .map(|(key, name)| json!({"key": key, "name": name}))
            .collect::<Vec<_>>(),
        "hidden": changes.hidden,
        "moved": changes.moved.iter()
            .map(|(function, to)| json!({"function": function, "to": to}))
            .collect::<Vec<_>>(),
        "look": changes.arrangement.map(Arrangement::as_str),
        "order": changes.order,
        "lead": changes.lead,
        "ways": changes.ways.map(Ways::as_str),
        "words": changes.words.as_str(),
    }))
}

/// The edits as sentences in `und explain` without a flag. Prints nothing
/// when the person changed nothing. A hidden feature is named by the list
/// of features, so it is not named again here.
pub fn print(db_path: &Path) -> Result<()> {
    let changes = changes(&Store::open(db_path)?)?;
    let mut lines: Vec<String> = Vec::new();
    for (key, name) in &changes.renamed {
        lines.push(format!("You renamed {} to {}.", shown(key), shown(name)));
    }
    for (function, to) in &changes.moved {
        lines.push(format!("You moved {} to {}.", shown(function), shown(to)));
    }
    if let Some(look) = changes.arrangement {
        lines.push(format!("You chose the {} look.", look.as_str()));
    }
    if changes.order.is_some() {
        lines.push("You chose the order of the features.".to_string());
    }
    if let Some(lead) = &changes.lead {
        lines.push(format!("You chose {} to come first.", shown(lead)));
    }
    match changes.ways {
        Some(Ways::Lines) => {
            lines.push("You chose to draw the walk-throughs as lines on the map.".to_string())
        }
        Some(Ways::Off) => {
            lines.push("You chose not to draw the walk-throughs as lines on the map.".to_string())
        }
        None => {}
    }
    if changes.words != Words::default() {
        lines.push(format!(
            "You chose {} words for the next questions to the agent.",
            changes.words.as_str()
        ));
    }
    if lines.is_empty() {
        return Ok(());
    }
    println!("\nYour own changes stay when the agent answers again:");
    for line in lines {
        println!("  {line}");
    }
    Ok(())
}
