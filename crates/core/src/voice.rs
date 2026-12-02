//! The two ways und words the same facts.
//!
//! The command line prints full sentences with capitals and periods. The
//! desktop app talks like a person sitting next to you and pointing at
//! the screen: lowercase, few punctuation marks, no period after the last
//! sentence. A function that writes text for both takes a `Voice`, and
//! the command line's wording is the default, so what it prints never
//! changes when the app's wording does.

/// How a text is worded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Voice {
    /// Sentences with capitals and periods, as the command line prints.
    #[default]
    Written,
    /// Lowercase with light punctuation, as the desktop app shows.
    Spoken,
}
