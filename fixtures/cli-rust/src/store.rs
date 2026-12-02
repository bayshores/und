//! Reads and writes the note files.

pub struct Note {
    pub text: String,
    pub tags: Vec<String>,
}

impl Note {
    pub fn new(text: &str) -> Note {
        Note {
            text: text.to_string(),
            tags: Vec::new(),
        }
    }
}

pub fn all() -> Vec<Note> {
    Vec::new()
}

pub fn save(_note: &Note) {}
