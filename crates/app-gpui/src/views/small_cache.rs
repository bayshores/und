//! Tiny bounded per-thread cache helper for view-layer syntax highlighting
//! and snippet extraction (`visual_lightbox`, `quiz_sheet`).
//!
//! Avoids unbounded growth while keeping repeated GPUI repaints zero-I/O and
//! zero-reparse.

use std::collections::HashMap;
use std::hash::Hash;

/// Fixed-capacity cache that clears cleanly when full.
#[allow(dead_code)] // Consumed in Wave 2 by visual_lightbox and quiz_sheet.
#[derive(Debug)]
pub struct SmallCache<K, V> {
    entries: HashMap<K, V>,
    max_entries: usize,
}

#[allow(dead_code)] // Consumed in Wave 2 by visual_lightbox and quiz_sheet.
impl<K: Eq + Hash, V: Clone> SmallCache<K, V> {
    /// Creates a new cache capped at `max_entries` (minimum 1).
    pub fn new(max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            max_entries: max_entries.max(1),
        }
    }

    /// Returns a cloned cached value for `key`, or computes, stores, and
    /// returns it on miss.
    pub fn get_or_insert_with(&mut self, key: K, compute: impl FnOnce() -> V) -> V {
        if let Some(hit) = self.entries.get(&key) {
            return hit.clone();
        }
        let value = compute();
        if self.entries.len() >= self.max_entries {
            self.entries.clear();
        }
        self.entries.insert(key, value.clone());
        value
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_hits_and_clears_at_capacity() {
        let mut cache = SmallCache::new(2);
        let mut calls = 0usize;

        let v1 = cache.get_or_insert_with("a", || {
            calls += 1;
            10
        });
        let v1_again = cache.get_or_insert_with("a", || {
            calls += 1;
            99
        });
        assert_eq!(v1, 10);
        assert_eq!(v1_again, 10);
        assert_eq!(calls, 1);

        let v2 = cache.get_or_insert_with("b", || {
            calls += 1;
            20
        });
        assert_eq!(v2, 20);
        assert_eq!(cache.len(), 2);

        // Inserting a third entry clears previous entries first so len stays bounded.
        let v3 = cache.get_or_insert_with("c", || {
            calls += 1;
            30
        });
        assert_eq!(v3, 30);
        assert_eq!(cache.len(), 1);
        assert_eq!(calls, 3);
    }
}
