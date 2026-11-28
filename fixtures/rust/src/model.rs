pub trait Describe {
    fn name(&self) -> String;

    fn describe(&self) -> String {
        self.name()
    }
}

#[derive(Default)]
pub struct Item;

impl Item {
    pub fn new() -> Item {
        Item
    }
}

impl Describe for Item {
    fn name(&self) -> String {
        String::new()
    }
}

pub enum Kind {
    A,
}

impl Kind {
    pub fn from_name(_name: &str) -> Option<Kind> {
        Some(Kind::A)
    }
}
