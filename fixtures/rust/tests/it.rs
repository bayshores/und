use shop::Store;

#[test]
fn opens() {
    let s = Store::open("p");
    s.save();
}
