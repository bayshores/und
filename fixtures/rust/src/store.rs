use super::util;
use crate::model::{Describe, Item};

pub struct Store {
    items: Vec<Item>,
    first: Item,
}

impl Store {
    pub fn open(_path: &str) -> Self {
        Store { items: Vec::new(), first: Item::new() }
    }

    pub fn save(&self) {
        self.flush();
        util::helper();
        self.first.describe();
    }

    fn flush(&self) {
        let _ = self.items.len();
    }
}
