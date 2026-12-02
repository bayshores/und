use std::path::Path;

use super::{build_graph, ProjectFile};
use crate::extract::extract;
use crate::lang::{classify, FileClass};
use crate::model::{Confidence, EdgeKind, Graph};

/// Build a graph from (path, source) pairs held in memory.
fn graph_of(sources: &[(&str, &str)]) -> (Graph, super::ResolveStats) {
    graph_at("/this/folder/does/not/exist", sources)
}

/// Like `graph_of`, for tests in which the project folder's name matters.
fn graph_at(root: &str, sources: &[(&str, &str)]) -> (Graph, super::ResolveStats) {
    let mut files: Vec<ProjectFile> = sources
        .iter()
        .map(|(path, source)| {
            let class = classify(path).expect("test file has a known extension");
            let facts = match class {
                FileClass::Code(_, grammar) => Some(extract(grammar, source).unwrap()),
                _ => None,
            };
            ProjectFile {
                path: path.to_string(),
                class,
                facts,
                loc: Some(crate::extract::count_lines(source)),
            }
        })
        .collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let linked = build_graph(Path::new(root), &files);
    (linked.graph, linked.stats)
}

fn edge(graph: &Graph, src: &str, kind: EdgeKind, dst: &str) -> Option<Confidence> {
    graph
        .edges
        .iter()
        .find(|e| e.src == src && e.dst == dst && e.kind == kind)
        .map(|e| e.confidence)
}

const PROJECT: &[(&str, &str)] = &[
    (
        "src/math.ts",
        "export function add(a, b) { return a + b; }\nexport const PI = 3;\n",
    ),
    (
        "src/index.ts",
        "export { add } from \"./math\";\nexport * from \"./shapes\";\n",
    ),
    (
        "src/shapes.ts",
        r#"import { add } from "./math";
export class Shape {
  area() { return 0; }
  describe() { return this.area(); }
}
export class Circle extends Shape {
  area() { return add(1, 2); }
  show() { return this.describe(); }
}
"#,
    ),
    (
        "src/app.ts",
        r#"import { add, Circle } from "./index";
import * as math from "./math";
function main() {
  add(1, 2);
  math.add(3, 4);
  const c = new Circle();
  c.show();
  c.map();
  fetch("x");
}
"#,
    ),
    (
        "src/app.test.ts",
        "import { add } from \"./math\";\nadd(1, 1);\n",
    ),
];

#[test]
fn imports_link_files() {
    let (graph, stats) = graph_of(PROJECT);
    for (src, dst) in [
        ("src/app.ts", "src/index.ts"),
        ("src/app.ts", "src/math.ts"),
        ("src/index.ts", "src/math.ts"),
        ("src/index.ts", "src/shapes.ts"),
        ("src/shapes.ts", "src/math.ts"),
        ("src/app.test.ts", "src/math.ts"),
    ] {
        assert_eq!(
            edge(&graph, src, EdgeKind::Imports, dst),
            Some(Confidence::Exact),
            "{src} -> {dst}"
        );
    }
    assert_eq!(
        edge(&graph, "src/math.ts", EdgeKind::TestedBy, "src/app.test.ts"),
        Some(Confidence::Inferred)
    );
    let ts = &stats["typescript"];
    assert_eq!(ts.imports_missing, 0);
    assert_eq!(ts.import_rate(), Some(100.0));
}

#[test]
fn calls_follow_imports_and_re_exports() {
    let (graph, _) = graph_of(PROJECT);
    let exact = Some(Confidence::Exact);

    // `add` imported through index.ts, which re-exports it from math.ts.
    assert_eq!(
        edge(
            &graph,
            "src/app.ts#main",
            EdgeKind::Calls,
            "src/math.ts#add"
        ),
        exact
    );
    // `new Circle()` through `export *`.
    assert_eq!(
        edge(
            &graph,
            "src/app.ts#main",
            EdgeKind::Calls,
            "src/shapes.ts#Circle"
        ),
        exact
    );
    // A call at the top level of a file comes from the file itself.
    assert_eq!(
        edge(
            &graph,
            "src/app.test.ts",
            EdgeKind::Calls,
            "src/math.ts#add"
        ),
        exact
    );
    assert_eq!(
        edge(
            &graph,
            "src/shapes.ts#Circle.area",
            EdgeKind::Calls,
            "src/math.ts#add"
        ),
        exact
    );
}

#[test]
fn jsx_references_produce_renders_edges_and_files_record_loc() {
    let (graph, _) = graph_of(&[
        ("src/Button.tsx", "export function Button() {\n  return <span />;\n}\n"),
        (
            "src/Page.tsx",
            "import { Button } from \"./Button\";\nexport function Page() {\n  return <Button />;\n}\n",
        ),
    ]);
    assert_eq!(
        edge(
            &graph,
            "src/Page.tsx#Page",
            EdgeKind::Renders,
            "src/Button.tsx#Button"
        ),
        Some(Confidence::Exact)
    );
    assert_eq!(
        edge(
            &graph,
            "src/Page.tsx#Page",
            EdgeKind::Calls,
            "src/Button.tsx#Button"
        ),
        None
    );
    let page_node = graph.nodes.iter().find(|n| n.id == "src/Page.tsx").unwrap();
    assert_eq!(page_node.loc, Some(4));
}

#[test]
fn a_component_wrapped_where_it_is_exported_is_still_shown() {
    // `connect(...)(Name)`, `memo(Name)` and a wrapper around a wrapper:
    // the file's default export is the component in the call.
    let (graph, _) = graph_of(&[
        (
            "src/Actions.js",
            "const Actions = props => {\n  return <span />;\n};\nexport default connect(() => ({}), mapDispatch)(Actions);\n",
        ),
        (
            "src/Row.jsx",
            "function Row() {\n  return <li />;\n}\nexport default memo(Row);\n",
        ),
        (
            "src/Side.jsx",
            "function Side() {\n  return <nav />;\n}\nexport default withRouter(connect(mapState)(Side));\n",
        ),
        // Not a component: a lowercase name, and a call with two things.
        (
            "src/store.js",
            "function reducer() {}\nexport default createStore(reducer);\n",
        ),
        (
            "src/pair.js",
            "function Left() {}\nfunction Right() {}\nexport default both(Left, Right);\n",
        ),
        (
            "src/Page.jsx",
            "import Actions from \"./Actions\";\nimport Row from \"./Row\";\nimport Side from \"./Side\";\nimport store from \"./store\";\nimport Pair from \"./pair\";\nexport function Page() {\n  store();\n  return <div><Actions /><Row /><Side /><Pair /></div>;\n}\n",
        ),
    ]);
    for shown in [
        "src/Actions.js#Actions",
        "src/Row.jsx#Row",
        "src/Side.jsx#Side",
    ] {
        assert_eq!(
            edge(&graph, "src/Page.jsx#Page", EdgeKind::Renders, shown),
            Some(Confidence::Exact),
            "{shown}"
        );
    }
    for other in ["src/pair.js#Left", "src/pair.js#Right"] {
        assert_eq!(
            edge(&graph, "src/Page.jsx#Page", EdgeKind::Renders, other),
            None,
            "{other}"
        );
    }
    assert_eq!(
        edge(
            &graph,
            "src/Page.jsx#Page",
            EdgeKind::Calls,
            "src/store.js#reducer"
        ),
        None
    );
}

#[test]
fn awaited_generic_ts_calls_resolve_cleanly() {
    let (graph, _) = graph_of(&[
        ("src/api.ts", "export async function postJson<T>(url: string): Promise<T> { return {} as T; }\n"),
        (
            "src/app.ts",
            "import { postJson } from \"./api\";\nexport async function run() {\n  return await postJson<{ id: string }>('/scans');\n}\n",
        ),
    ]);
    assert_eq!(
        edge(
            &graph,
            "src/app.ts#run",
            EdgeKind::Calls,
            "src/api.ts#postJson"
        ),
        Some(Confidence::Exact)
    );
}

#[test]
fn this_calls_use_the_class_and_its_parents() {
    let (graph, _) = graph_of(PROJECT);
    let exact = Some(Confidence::Exact);
    assert_eq!(
        edge(
            &graph,
            "src/shapes.ts#Circle",
            EdgeKind::Inherits,
            "src/shapes.ts#Shape"
        ),
        exact
    );
    // this.area() inside Shape is Shape.area, not Circle.area.
    assert_eq!(
        edge(
            &graph,
            "src/shapes.ts#Shape.describe",
            EdgeKind::Calls,
            "src/shapes.ts#Shape.area"
        ),
        exact
    );
    // this.describe() inside Circle is inherited from Shape.
    assert_eq!(
        edge(
            &graph,
            "src/shapes.ts#Circle.show",
            EdgeKind::Calls,
            "src/shapes.ts#Shape.describe"
        ),
        exact
    );
}

#[test]
fn unknown_receivers_link_only_when_the_name_is_unique() {
    let (graph, stats) = graph_of(PROJECT);
    // `const c = new Circle(); c.show()`: the code states what `c` is.
    assert_eq!(
        edge(
            &graph,
            "src/app.ts#main",
            EdgeKind::Calls,
            "src/shapes.ts#Circle.show"
        ),
        Some(Confidence::Exact)
    );
    // `c.map()` is a built-in name and `fetch` is a global: no edges.
    assert!(graph
        .edges
        .iter()
        .all(|e| !e.dst.ends_with("map") && !e.dst.ends_with("fetch")));
    assert!(stats["typescript"].refs_outside >= 2);

    // Here nothing says what `thing` is, but `b.ts` imports from `a.ts`
    // and only one `show` is in sight.
    let (graph, _) = graph_of(&[
        (
            "a.ts",
            "export class Banner { show() {} }\nexport const SIZE = 3;\n",
        ),
        (
            "b.ts",
            "import { SIZE } from \"./a\";\nfunction reveal(thing) { thing.show(); }\n",
        ),
        ("c.ts", "function reveal(thing) { thing.show(); }\n"),
    ]);
    assert_eq!(
        edge(&graph, "b.ts#reveal", EdgeKind::Calls, "a.ts#Banner.show"),
        Some(Confidence::Inferred)
    );
    // `c.ts` imports nothing, so the same name is not enough there.
    assert_eq!(
        edge(&graph, "c.ts#reveal", EdgeKind::Calls, "a.ts#Banner.show"),
        None
    );
}

#[test]
fn ambiguous_names_make_no_edge() {
    let (graph, stats) = graph_of(&[
        ("a.ts", "export class A { run() {} }\n"),
        ("b.ts", "export class B { run() {} }\n"),
        (
            "c.ts",
            "import { A } from \"./a\";\nimport { B } from \"./b\";\nfunction go(x) { x.run(); }\n",
        ),
    ]);
    assert!(graph.edges.iter().all(|e| e.kind != EdgeKind::Calls));
    assert_eq!(stats["typescript"].refs_ambiguous, 1);
}

#[test]
fn folders_files_and_symbols_are_nested() {
    let (graph, _) = graph_of(PROJECT);
    let parent_of = |id: &str| {
        graph
            .nodes
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.parent.clone())
    };
    assert_eq!(parent_of("src/").as_deref(), Some("./"));
    assert_eq!(parent_of("src/shapes.ts").as_deref(), Some("src/"));
    assert_eq!(
        parent_of("src/shapes.ts#Circle").as_deref(),
        Some("src/shapes.ts")
    );
    assert_eq!(
        parent_of("src/shapes.ts#Circle.area").as_deref(),
        Some("src/shapes.ts#Circle")
    );
}

#[test]
fn written_types_link_member_calls_exactly() {
    let (graph, stats) = graph_of(&[
        (
            "cart.ts",
            "export class Cart { add() {} }\nexport class Wishlist { add() {} }\nexport interface Store { save(): void }\n",
        ),
        (
            "shop.ts",
            r#"import { Cart, Wishlist, Store } from "./cart";
class Shop {
  wishes = new Wishlist();
  constructor(private store: Store) {}
  run(cart: Cart) {
    cart.add();
    this.wishes.add();
    this.store.save();
    const second = new Cart();
    second.add();
  }
}
"#,
        ),
    ]);
    let exact = Some(Confidence::Exact);
    // Two classes have `add`, so without the written types this is ambiguous.
    assert_eq!(
        edge(
            &graph,
            "shop.ts#Shop.run",
            EdgeKind::Calls,
            "cart.ts#Cart.add"
        ),
        exact
    );
    assert_eq!(
        edge(
            &graph,
            "shop.ts#Shop.run",
            EdgeKind::Calls,
            "cart.ts#Wishlist.add"
        ),
        exact
    );
    // A call through an interface links to the interface's method.
    assert_eq!(
        edge(
            &graph,
            "shop.ts#Shop.run",
            EdgeKind::Calls,
            "cart.ts#Store.save"
        ),
        exact
    );
    assert_eq!(stats["typescript"].refs_unlinked, 0);
}

const PYTHON_PROJECT: &[(&str, &str)] = &[
    ("shop/__init__.py", "from .cart import Cart\n"),
    (
        "shop/cart.py",
        r#"from .pay import Card
from . import pay

class Base:
    def describe(self):
        return self.total()

    def total(self):
        return 0

class Cart(Base):
    def __init__(self):
        self.card = Card()

    def total(self):
        return 5

    def checkout(self):
        self.card.charge(self.total())
        self.describe()
        pay.refund(1)
"#,
    ),
    (
        "shop/pay.py",
        r#"class Card:
    def charge(self, amount):
        return amount

def refund(amount):
    return amount
"#,
    ),
    (
        "main.py",
        r#"from shop import Cart
from shop.pay import *
import shop.pay as payments

def run():
    cart = Cart()
    cart.checkout()
    refund(2)
    payments.refund(3)
    print("done")
"#,
    ),
    (
        "tests/test_cart.py",
        "from shop.cart import Cart\n\ndef test_total():\n    Cart().total()\n",
    ),
];

#[test]
fn python_calls_follow_imports_classes_and_modules() {
    let (graph, stats) = graph_of(PYTHON_PROJECT);
    let calls = |src: &str, dst: &str| edge(&graph, src, EdgeKind::Calls, dst);

    // `from shop import Cart` goes through `shop/__init__.py` to the class.
    assert_eq!(
        calls("main.py#run", "shop/cart.py#Cart"),
        Some(Confidence::Exact)
    );
    // `cart = Cart()` tells us the type of `cart`.
    assert_eq!(
        calls("main.py#run", "shop/cart.py#Cart.checkout"),
        Some(Confidence::Exact)
    );
    // `from shop.pay import *` and `import shop.pay as payments`.
    assert_eq!(
        calls("main.py#run", "shop/pay.py#refund"),
        Some(Confidence::Exact)
    );

    // Inside the class: self, a field with a known type, an inherited
    // method, and a module imported with `from . import pay`.
    let checkout = "shop/cart.py#Cart.checkout";
    assert_eq!(
        calls(checkout, "shop/pay.py#Card.charge"),
        Some(Confidence::Exact)
    );
    assert_eq!(
        calls(checkout, "shop/cart.py#Cart.total"),
        Some(Confidence::Exact)
    );
    assert_eq!(
        calls(checkout, "shop/cart.py#Base.describe"),
        Some(Confidence::Exact)
    );
    assert_eq!(
        calls(checkout, "shop/pay.py#refund"),
        Some(Confidence::Exact)
    );
    assert_eq!(
        edge(
            &graph,
            "shop/cart.py#Cart",
            EdgeKind::Inherits,
            "shop/cart.py#Base"
        ),
        Some(Confidence::Exact)
    );

    // File-level edges.
    let imports = |src: &str, dst: &str| edge(&graph, src, EdgeKind::Imports, dst).is_some();
    assert!(imports("main.py", "shop/__init__.py"));
    assert!(imports("main.py", "shop/pay.py"));
    assert!(imports("shop/cart.py", "shop/pay.py"));
    assert!(edge(
        &graph,
        "shop/cart.py",
        EdgeKind::TestedBy,
        "tests/test_cart.py"
    )
    .is_some());

    let python = &stats["python"];
    assert_eq!(
        python.imports_missing, 0,
        "every import inside the project is found"
    );
    assert_eq!(
        python.refs_unlinked, 0,
        "every call to project code is linked"
    );
}

const RUST_PROJECT: &[(&str, &str)] = &[
    (
        "src/lib.rs",
        r#"pub mod model;
pub mod store;
mod util;

pub use store::Store;

pub fn run() {
    let store = Store::open("x");
    store.save();
    model::Kind::from_name("a");
    util::helper();
    crate::util::helper();
}
"#,
    ),
    (
        "src/store.rs",
        r#"use crate::model::{Describe, Item};
use super::util;

pub struct Store {
    items: Vec<Item>,
    first: Item,
}

impl Store {
    pub fn open(path: &str) -> Self {
        Store { items: Vec::new(), first: Item::new() }
    }

    pub fn save(&self) {
        self.flush();
        util::helper();
        self.first.describe();
    }

    fn flush(&self) {}
}
"#,
    ),
    (
        "src/model.rs",
        r#"pub trait Describe {
    fn name(&self) -> String;

    fn describe(&self) -> String {
        self.name()
    }
}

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
    pub fn from_name(name: &str) -> Option<Kind> {
        None
    }
}
"#,
    ),
    ("src/util.rs", "pub fn helper() {}\n"),
    (
        "tests/it.rs",
        "use shop::Store;\n\n#[test]\nfn opens() {\n    let s = Store::open(\"p\");\n    s.save();\n}\n",
    ),
];

#[test]
fn rust_calls_follow_modules_impl_blocks_and_traits() {
    let (graph, stats) = graph_at("/code/shop", RUST_PROJECT);
    let calls = |src: &str, dst: &str| edge(&graph, src, EdgeKind::Calls, dst);
    let exact = Some(Confidence::Exact);

    // `pub use store::Store` and `Store::open(..)`: a function of an `impl` block.
    assert_eq!(calls("src/lib.rs#run", "src/store.rs#Store.open"), exact);
    // `let store = Store::open(..)`: `open` returns `Self`, so `store` is a `Store`.
    assert_eq!(calls("src/lib.rs#run", "src/store.rs#Store.save"), exact);
    // A path through a module to a type: `model::Kind::from_name(..)`.
    assert_eq!(
        calls("src/lib.rs#run", "src/model.rs#Kind.from_name"),
        exact
    );
    // `util::helper()` after `mod util;`, and `crate::util::helper()`.
    assert_eq!(calls("src/lib.rs#run", "src/util.rs#helper"), exact);

    let save = "src/store.rs#Store.save";
    assert_eq!(calls(save, "src/store.rs#Store.flush"), exact);
    assert_eq!(calls(save, "src/util.rs#helper"), exact);
    // `self.first.describe()`: the field is an `Item`, and `describe` comes
    // from the trait `Describe` that `Item` implements.
    assert_eq!(calls(save, "src/model.rs#Describe.describe"), exact);
    assert_eq!(
        calls(
            "src/model.rs#Describe.describe",
            "src/model.rs#Describe.name"
        ),
        exact
    );
    assert_eq!(
        edge(
            &graph,
            "src/model.rs#Item",
            EdgeKind::Implements,
            "src/model.rs#Describe"
        ),
        exact
    );

    // A test file uses the crate by its name, the name of the project folder.
    assert_eq!(calls("tests/it.rs#opens", "src/store.rs#Store.open"), exact);
    assert_eq!(calls("tests/it.rs#opens", "src/store.rs#Store.save"), exact);
    assert!(edge(&graph, "src/lib.rs", EdgeKind::TestedBy, "tests/it.rs").is_some());

    // Methods are shown inside their type.
    let open = graph
        .nodes
        .iter()
        .find(|n| n.id == "src/store.rs#Store.open")
        .unwrap();
    assert_eq!(open.parent.as_deref(), Some("src/store.rs#Store"));
    assert!(edge(&graph, "src/lib.rs", EdgeKind::Imports, "src/store.rs").is_some());
    assert!(edge(&graph, "src/store.rs", EdgeKind::Imports, "src/util.rs").is_some());

    let rust = &stats["rust"];
    assert_eq!(
        rust.imports_missing, 0,
        "every import inside the project is found"
    );
    assert_eq!(
        rust.refs_unlinked, 0,
        "every call to project code is linked"
    );
    assert_eq!(rust.refs_inferred, 0, "nothing had to be guessed");
}

const GO_PROJECT: &[(&str, &str)] = &[
    (
        "main.go",
        r#"package main

import (
	"fmt"

	st "example.com/shop/internal/pay"
	"example.com/shop/store"
)

func main() {
	s := store.New("x")
	s.Save()
	card := st.Card{}
	card.Charge(5)
	fmt.Println(helper())
}
"#,
    ),
    ("util.go", "package main\n\nfunc helper() string { return \"\" }\n"),
    (
        "store/store.go",
        r#"package store

type Base struct{}

func (b *Base) Touch() {}

type Store struct {
	Base
	path string
	log  *Logger
}

func New(path string) *Store { return &Store{path: path} }

func (s *Store) Save() error {
	s.flush()
	s.Touch()
	s.log.Write("saved")
	return nil
}
"#,
    ),
    (
        "store/flush.go",
        "package store\n\nfunc (s *Store) flush() {}\n\ntype Logger struct{}\n\nfunc (l *Logger) Write(text string) {}\n",
    ),
    (
        "store/store_test.go",
        "package store\n\nimport \"testing\"\n\nfunc TestSave(t *testing.T) {\n\ts := New(\"p\")\n\ts.Save()\n}\n",
    ),
    ("internal/pay/card.go", "package pay\n\ntype Card struct{}\n\nfunc (c Card) Charge(amount int) {}\n"),
];

#[test]
fn go_calls_follow_packages_methods_and_embedding() {
    let (graph, stats) = graph_of(GO_PROJECT);
    let calls = |src: &str, dst: &str| edge(&graph, src, EdgeKind::Calls, dst);
    let exact = Some(Confidence::Exact);

    // `store.New(..)`: a function of an imported package.
    assert_eq!(calls("main.go#main", "store/store.go#New"), exact);
    // `s := store.New(..)`: `New` returns `*Store`, so `s` is a `Store`.
    assert_eq!(calls("main.go#main", "store/store.go#Store.Save"), exact);
    // A package imported under another name: `st.Card{}` and its method.
    assert_eq!(calls("main.go#main", "internal/pay/card.go#Card"), exact);
    assert_eq!(
        calls("main.go#main", "internal/pay/card.go#Card.Charge"),
        exact
    );
    // The files of one folder share their names: `helper` is in `util.go`.
    assert_eq!(calls("main.go#main", "util.go#helper"), exact);

    let save = "store/store.go#Store.Save";
    // A method written in another file of the package.
    assert_eq!(calls(save, "store/flush.go#Store.flush"), exact);
    // A method of the struct that `Store` embeds.
    assert_eq!(calls(save, "store/store.go#Base.Touch"), exact);
    // `s.log.Write(..)`: the field is a `*Logger`.
    assert_eq!(calls(save, "store/flush.go#Logger.Write"), exact);
    assert_eq!(
        edge(
            &graph,
            "store/store.go#Store",
            EdgeKind::Inherits,
            "store/store.go#Base"
        ),
        exact
    );

    // An import leads to the files of the package that are used.
    let imports = |src: &str, dst: &str| edge(&graph, src, EdgeKind::Imports, dst).is_some();
    assert!(imports("main.go", "store/store.go"));
    assert!(imports("main.go", "internal/pay/card.go"));
    assert!(!imports("main.go", "store/flush.go"));
    assert!(edge(
        &graph,
        "store/store.go",
        EdgeKind::TestedBy,
        "store/store_test.go"
    )
    .is_some());
    assert_eq!(
        calls("store/store_test.go#TestSave", "store/store.go#Store.Save"),
        exact
    );

    let go = &stats["go"];
    assert_eq!(
        go.imports_missing, 0,
        "every import inside the project is found"
    );
    assert_eq!(go.refs_unlinked, 0, "every call to project code is linked");
}

#[test]
fn a_method_of_another_language_is_never_guessed() {
    let (graph, _) = graph_of(&[
        (
            "view.rs",
            "pub struct Index;\n\nimpl Index {\n    pub fn view(&self) {}\n}\n",
        ),
        ("app.ts", "function show(api) { api.view(); }\n"),
    ]);
    assert!(graph.edges.iter().all(|e| e.kind != EdgeKind::Calls));
}

#[test]
fn a_call_on_a_library_type_is_not_guessed() {
    let (graph, stats) = graph_of(&[
        ("src/lib.rs", "mod tree;\nmod walker;\n"),
        ("src/tree.rs", "pub struct Tree;\n\nimpl Tree {\n    pub fn walk(&self) {}\n}\n"),
        (
            "src/walker.rs",
            "use crate::tree::Tree;\nuse syntax::Node;\n\nfn visit(node: Node, tree: &Tree) {\n    node.walk();\n    tree.walk();\n}\n",
        ),
    ]);
    // `tree` is our `Tree`. `node` is a library's `Node`, which has its own `walk`.
    let to_walk: Vec<_> = graph
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Calls && e.dst == "src/tree.rs#Tree.walk")
        .collect();
    assert_eq!(to_walk.len(), 1);
    assert_eq!(to_walk[0].confidence, Confidence::Exact);
    assert_eq!(stats["rust"].refs_unlinked, 0);
}

#[test]
fn data_links_follow_scope_imports_and_packages() {
    let (graph, _) = graph_of(&[
        (
            "app/store.py",
            "SCANS = {}\nclass Cache:\n    items = []\n\ndef add(key, scan):\n    SCANS[key] = scan\n",
        ),
        ("app/__init__.py", "from .store import SCANS\n"),
        (
            "app/api.py",
            r#"from app.store import SCANS, Cache
from app import store

def count():
    return len(SCANS)

def clear():
    store.SCANS.clear()
    Cache.items.append(1)
"#,
        ),
        (
            "app/views.py",
            "from app import SCANS\n\ndef show():\n    return SCANS\n",
        ),
        (
            "web/state.ts",
            "export const queue: string[] = [];\nexport class Registry { static entries = new Map(); }\nexport function makeQueue() {}\n",
        ),
        (
            "web/app.ts",
            r#"import { queue, Registry } from "./state";
import * as state from "./state";
export function add(item: string) {
  queue.push(item);
  Registry.entries.set(item, 1);
}
export function size() {
  return state.queue.length;
}
"#,
        ),
        (
            "go/store/users.go",
            "package store\n\nvar Users = map[string]int{}\n",
        ),
        (
            "go/store/add.go",
            "package store\n\nfunc Add(name string) { Users[name] = 1 }\n",
        ),
        (
            "go/main.go",
            r#"package main

import "example.com/shop/go/store"

func main() { _ = store.Users["a"] }
"#,
        ),
        (
            "src/lib.rs",
            "mod names;\nuse crate::names::RESERVED;\n\npub fn check(word: &str) -> bool { RESERVED.contains(&word) }\n",
        ),
        ("src/names.rs", "pub const RESERVED: &[&str] = &[\"self\"];\n"),
    ]);
    let link = |src: &str, kind: EdgeKind, dst: &str| edge(&graph, src, kind, dst);
    let exact = Some(Confidence::Exact);
    let (reads, writes) = (EdgeKind::Reads, EdgeKind::Writes);

    let data: Vec<&str> = graph
        .nodes
        .iter()
        .filter(|node| node.kind == crate::model::NodeKind::Data)
        .map(|node| node.id.as_str())
        .collect();
    assert_eq!(
        data,
        [
            "app/store.py#SCANS",
            "app/store.py#Cache.items",
            "go/store/users.go#Users",
            "src/names.rs#RESERVED",
            "web/state.ts#queue",
            "web/state.ts#Registry.entries",
        ]
    );
    assert!(link(
        "app/store.py#Cache",
        EdgeKind::Contains,
        "app/store.py#Cache.items"
    )
    .is_some());

    // Python: the file's own data, an import, a module and a class.
    assert_eq!(
        link("app/store.py#add", writes, "app/store.py#SCANS"),
        exact
    );
    assert_eq!(link("app/api.py#count", reads, "app/store.py#SCANS"), exact);
    assert_eq!(
        link("app/api.py#clear", writes, "app/store.py#SCANS"),
        exact
    );
    assert_eq!(
        link("app/api.py#clear", writes, "app/store.py#Cache.items"),
        exact
    );
    // Through the package's `__init__.py`.
    assert_eq!(
        link("app/views.py#show", reads, "app/store.py#SCANS"),
        exact
    );

    // TypeScript: an import, a class static and a namespace.
    assert_eq!(link("web/app.ts#add", writes, "web/state.ts#queue"), exact);
    assert_eq!(
        link("web/app.ts#add", writes, "web/state.ts#Registry.entries"),
        exact
    );
    assert_eq!(link("web/app.ts#size", reads, "web/state.ts#queue"), exact);

    // Go: another file of the same package, and another package.
    assert_eq!(
        link("go/store/add.go#Add", writes, "go/store/users.go#Users"),
        exact
    );
    assert_eq!(
        link("go/main.go#main", reads, "go/store/users.go#Users"),
        exact
    );

    // Rust: a `use` of a constant.
    assert_eq!(
        link("src/lib.rs#check", reads, "src/names.rs#RESERVED"),
        exact
    );

    // Nothing else reads or writes data, and no call goes to it.
    let data_edges = graph
        .edges
        .iter()
        .filter(|e| matches!(e.kind, EdgeKind::Reads | EdgeKind::Writes))
        .count();
    assert_eq!(data_edges, 11);
}
