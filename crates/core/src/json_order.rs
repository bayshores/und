//! One key order for JSON objects, whatever the build.
//!
//! A `serde_json::Map` keeps its keys sorted, unless some crate in the
//! same build turns on serde_json's `preserve_order` (the desktop app's
//! `gpui` does). Then it keeps them in the order they were written. So
//! und never lets that order reach what it reports, stores or writes: it
//! walks an object's keys sorted, and sorts an object's keys before it
//! writes the object as text.

use serde_json::{Map, Value};

/// The entries of `map`, sorted by key.
pub fn entries(map: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut entries: Vec<(&String, &Value)> = map.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    entries
}

/// The keys of `map`, sorted.
pub fn keys(map: &Map<String, Value>) -> Vec<&String> {
    entries(map).into_iter().map(|(key, _)| key).collect()
}

/// `value` with the keys of every object in it sorted, so it is written as
/// the same text in every build.
pub fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, sorted(value)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An object whose keys were written out of order, as an agent may
    /// write them.
    fn unsorted() -> Map<String, Value> {
        let mut map = Map::new();
        map.insert("zebra".into(), Value::from(1));
        map.insert(
            "apple".into(),
            serde_json::json!({ "y": 2, "b": [{ "q": 1, "c": 2 }] }),
        );
        map.insert("mango".into(), Value::from(3));
        map
    }

    #[test]
    fn keys_come_sorted_in_every_build() {
        let map = unsorted();
        assert_eq!(keys(&map), ["apple", "mango", "zebra"]);
        let values: Vec<&Value> = entries(&map).into_iter().map(|(_, v)| v).collect();
        assert_eq!(values[2], &Value::from(1));
    }

    #[test]
    fn a_sorted_object_is_written_as_one_text_in_every_build() {
        assert_eq!(
            sorted(Value::Object(unsorted())).to_string(),
            r#"{"apple":{"b":[{"c":2,"q":1}],"y":2},"mango":3,"zebra":1}"#
        );
    }
}
