//! The list of all notes, kept next to them so that `notes list` is fast.

use crate::store;

/// Reads every note file and writes the list again.
pub fn rebuild() {
    let notes = store::all();
    println!("{} notes", notes.len());
}
