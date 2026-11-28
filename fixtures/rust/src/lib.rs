pub mod model;
pub mod store;
mod util;

pub use store::Store;

/// Opens the store and saves it once.
pub fn run() {
    let store = Store::open("x");
    store.save();
    model::Kind::from_name("a");
    util::helper();
    crate::util::helper();
}
