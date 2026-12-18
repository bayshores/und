use super::extract;
use crate::lang::Grammar;
use crate::model::{
    CommandHandler, DataAccess, DataShape, DefKind, FileFacts, ImportKind, RefKind,
};

#[test]
fn finds_definitions_and_nesting() {
    let source = r#"
/** Adds two numbers. */
export function add(a: number, b: number) { return a + b; }

export default class Cart {
  items: number[] = [];
  total() { return this.items.reduce(add, 0); }
  clear = () => { this.items = []; };
}

const helper = (x: number) => x * 2;
interface Shape { area(): number }
type Id = string;
enum Color { Red }
"#;
    let facts = extract(Grammar::TypeScript, source).unwrap();
    let names: Vec<(&str, DefKind)> = facts
        .defs
        .iter()
        .map(|d| (d.name.as_str(), d.kind))
        .collect();
    assert_eq!(
        names,
        vec![
            ("add", DefKind::Function),
            ("Cart", DefKind::Class),
            ("total", DefKind::Method),
            ("clear", DefKind::Method),
            ("helper", DefKind::Function),
            ("Shape", DefKind::Interface),
            ("area", DefKind::Method),
            ("Id", DefKind::Type),
            ("Color", DefKind::Enum),
        ]
    );

    let add = &facts.defs[0];
    assert!(add.exported && !add.default_export);
    assert_eq!(add.doc.as_deref(), Some("Adds two numbers."));
    assert_eq!(add.signature, "function add(a: number, b: number)");
    assert_eq!(add.start_line, 3);

    let cart = &facts.defs[1];
    assert!(cart.exported && cart.default_export);
    assert_eq!(facts.defs[2].parent, Some(1), "total is inside Cart");
    assert_eq!(facts.defs[3].parent, Some(1), "clear is inside Cart");
    assert!(!facts.defs[4].exported);
}

#[test]
fn reads_imports_and_exports() {
    let source = r#"
import React, { useState, useMemo as memo } from "react";
import * as utils from "./utils";
import "./side-effect";
export { a, b as c } from "./letters";
export * from "./everything";
export * as ns from "./namespace";
const fs = require("fs");
const { join, resolve: res } = require("path");
const lazy = () => import("./lazy");
function local() {}
export { local as renamed };
export default local;
"#;
    let facts = extract(Grammar::TypeScript, source).unwrap();
    let summary: Vec<String> = facts
        .imports
        .iter()
        .map(|i| {
            let names: Vec<String> = i
                .names
                .iter()
                .map(|n| format!("{}>{}", n.name, n.local))
                .collect();
            format!("{:?} {} [{}]", i.kind, i.source, names.join(","))
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            "Import react [default>React,useState>useState,useMemo>memo]",
            "Import ./utils [*>utils]",
            "Import ./side-effect []",
            "ReExport ./letters [a>a,b>c]",
            "ReExport ./everything [*>*]",
            "ReExport ./namespace [*>ns]",
            "Require fs [*>fs]",
            "Require path [join>join,resolve>res]",
            "Dynamic ./lazy []",
        ]
    );
    assert_eq!(facts.imports[0].kind, ImportKind::Import);

    let exports: Vec<String> = facts
        .exports
        .iter()
        .map(|e| format!("{}>{}", e.local, e.exported))
        .collect();
    assert_eq!(exports, vec!["local>renamed", "local>default"]);
}

#[test]
fn finds_references_and_their_enclosing_definition() {
    let source = r#"
class Dog extends Animal implements Pet {
  speak() { this.bark(); helper(); new Sound(); other.run(); a.b.deep(); }
}
function App() { return <Layout><div /><Button /></Layout>; }
const Fancy = memo(() => <App />);
"#;
    let facts = extract(Grammar::Tsx, source).unwrap();
    let refs: Vec<String> = facts
        .refs
        .iter()
        .map(|r| {
            let inside = r.in_def.map(|i| facts.defs[i].name.as_str()).unwrap_or("-");
            let receiver = r.receiver.as_deref().unwrap_or("-");
            format!("{:?} {} recv={} in={}", r.kind, r.name, receiver, inside)
        })
        .collect();
    assert_eq!(
        refs,
        vec![
            "Extends Animal recv=- in=Dog",
            "Implements Pet recv=- in=Dog",
            "Call bark recv=this in=speak",
            "Call helper recv=- in=speak",
            "New Sound recv=- in=speak",
            "Call run recv=other in=speak",
            "Call deep recv= in=speak",
            "Jsx Layout recv=- in=App",
            "Jsx Button recv=- in=App",
            "Call memo recv=- in=Fancy",
            "Jsx App recv=- in=Fancy",
        ]
    );
    assert!(facts
        .refs
        .iter()
        .all(|r| r.kind != RefKind::Jsx || r.name != "div"));
    // `Fancy` is a wrapped component at the top level, so it is a definition.
    assert!(facts
        .defs
        .iter()
        .any(|d| d.name == "Fancy" && d.kind == DefKind::Function));
}

#[test]
fn wrapped_functions_inside_other_functions_are_not_definitions() {
    let source = r#"
function Panel() {
  const onClick = useCallback(() => {}, []);
  return onClick;
}
"#;
    let facts = extract(Grammar::Tsx, source).unwrap();
    let names: Vec<&str> = facts.defs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, vec!["Panel"]);
}

#[test]
fn reads_variable_types() {
    let source = r#"
class Checkout {
  log: Logger;
  cart = new Cart();
  constructor(private store: Store) {}
  pay(card: Card, note?: Note) {
    const receipt = new Receipt();
    const total: Money = this.cart.total();
  }
}
"#;
    let facts = extract(Grammar::TypeScript, source).unwrap();
    let mut seen: Vec<String> = facts
        .var_types
        .iter()
        .map(|v| {
            let inside = v.in_def.map(|i| facts.defs[i].name.as_str()).unwrap_or("-");
            let field = if v.field { "field" } else { "var" };
            format!("{field} {}: {} in {inside}", v.name, v.type_name)
        })
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        vec![
            "field cart: Cart in Checkout",
            "field log: Logger in Checkout",
            "field store: Store in constructor",
            "var card: Card in pay",
            "var note: Note in pay",
            "var receipt: Receipt in pay",
            "var store: Store in constructor",
            "var total: Money in pay",
        ]
    );
    // `this.cart.total()` keeps `this.cart` as its receiver.
    assert!(facts
        .refs
        .iter()
        .any(|r| r.name == "total" && r.receiver.as_deref() == Some("this.cart")));
}

#[test]
fn python_definitions_imports_and_references() {
    let source = r#"
import os.path
import shop.cart as cart_module
from .pay import Card, refund as give_back
from shop import *

def helper(x):
    """Doubles a number.

    More text that is not kept.
    """
    return x * 2

class Cart(Base):
    """A shopping cart."""

    def __init__(self, card: Card):
        self.card = Card()
        self.total = 0

    @property
    def size(self):
        return helper(self.total)

    def pay(self):
        self.card.charge(self.total)
        self.size()
        super().pay()
        cart_module.audit(self)

    def inner_user(self):
        def local():
            return 1
        return local()
"#;
    let facts = extract(Grammar::Python, source).unwrap();

    let names: Vec<(&str, DefKind, Option<usize>)> = facts
        .defs
        .iter()
        .map(|d| (d.name.as_str(), d.kind, d.parent))
        .collect();
    assert_eq!(
        names,
        vec![
            ("helper", DefKind::Function, None),
            ("Cart", DefKind::Class, None),
            ("__init__", DefKind::Method, Some(1)),
            ("size", DefKind::Method, Some(1)),
            ("pay", DefKind::Method, Some(1)),
            ("inner_user", DefKind::Method, Some(1)),
            ("local", DefKind::Function, Some(5)),
        ]
    );
    assert_eq!(facts.defs[0].doc.as_deref(), Some("Doubles a number."));
    assert_eq!(facts.defs[0].signature, "def helper(x)");
    assert!(facts.defs[0].exported && facts.defs[1].exported);
    assert!(!facts.defs[2].exported);
    assert_eq!(facts.defs[1].doc.as_deref(), Some("A shopping cart."));

    let imports: Vec<(&str, Vec<(&str, &str)>)> = facts
        .imports
        .iter()
        .map(|i| {
            (
                i.source.as_str(),
                i.names
                    .iter()
                    .map(|n| (n.name.as_str(), n.local.as_str()))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        imports,
        vec![
            ("os.path", vec![("*", "os.path")]),
            ("shop.cart", vec![("*", "cart_module")]),
            (".pay", vec![("Card", "Card"), ("refund", "give_back")]),
            ("shop", vec![("*", "*")]),
        ]
    );
    assert!(facts.imports.iter().all(|i| i.kind == ImportKind::Import));

    let refs: Vec<(&str, RefKind, Option<&str>)> = facts
        .refs
        .iter()
        .map(|r| (r.name.as_str(), r.kind, r.receiver.as_deref()))
        .collect();
    for expected in [
        ("Base", RefKind::Extends, None),
        ("Card", RefKind::Call, None),
        ("helper", RefKind::Call, None),
        ("charge", RefKind::Call, Some("this.card")),
        ("size", RefKind::Call, Some("this")),
        ("pay", RefKind::Call, Some("super")),
        ("audit", RefKind::Call, Some("cart_module")),
        ("local", RefKind::Call, None),
    ] {
        assert!(
            refs.contains(&expected),
            "missing reference {expected:?} in {refs:?}"
        );
    }

    let types: Vec<(&str, &str, bool)> = facts
        .var_types
        .iter()
        .map(|v| (v.name.as_str(), v.type_name.as_str(), v.field))
        .collect();
    assert!(types.contains(&("card", "Card", false)), "{types:?}");
    assert!(types.contains(&("card", "Card", true)), "{types:?}");
}

#[test]
fn rust_definitions_imports_and_references() {
    let source = r#"use std::collections::HashMap;
use crate::model::{self, Item as Thing, Kind::*};
pub use self::store::Store;
mod store;

/// A shop.
#[derive(Debug)]
pub struct Shop {
    items: Vec<Thing>,
    store: Arc<Store>,
}

impl Shop {
    /// Makes a shop.
    pub fn new() -> Self {
        Shop { items: Vec::new(), store: Arc::new(Store::open()) }
    }

    fn total(&self) -> u32 {
        self.store.count() + helper::<u32>() + Self::base()
    }

    fn base() -> u32 {
        1
    }
}

impl Describe for Shop {
    fn name(&self) -> String {
        model::label()
    }
}

fn helper<T>() -> u32 {
    let s = Store::open().unwrap();
    s.count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check() {
        helper::<u8>();
    }
}
"#;
    let facts = extract(Grammar::Rust, source).unwrap();

    let defs: Vec<(&str, DefKind, Option<&str>, Option<&str>)> = facts
        .defs
        .iter()
        .map(|d| {
            (
                d.name.as_str(),
                d.kind,
                d.owner.as_deref(),
                d.returns.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        defs,
        vec![
            ("Shop", DefKind::Class, None, None),
            ("new", DefKind::Method, Some("Shop"), Some("Shop")),
            ("total", DefKind::Method, Some("Shop"), Some("u32")),
            ("base", DefKind::Method, Some("Shop"), Some("u32")),
            ("name", DefKind::Method, Some("Shop"), Some("String")),
            ("helper", DefKind::Function, None, Some("u32")),
            ("check", DefKind::Function, None, None),
        ]
    );
    assert_eq!(facts.defs[0].doc.as_deref(), Some("A shop."));
    assert_eq!(facts.defs[0].signature, "pub struct Shop");
    assert_eq!(facts.defs[1].doc.as_deref(), Some("Makes a shop."));
    assert!(facts.defs[0].exported && facts.defs[1].exported && !facts.defs[2].exported);
    assert!(facts.defs.iter().all(|d| d.parent.is_none()));

    let imports: Vec<(&str, &str, &str, ImportKind)> = facts
        .imports
        .iter()
        .map(|i| {
            (
                i.source.as_str(),
                i.names[0].name.as_str(),
                i.names[0].local.as_str(),
                i.kind,
            )
        })
        .collect();
    assert_eq!(
        imports,
        vec![
            ("std::collections", "HashMap", "HashMap", ImportKind::Import),
            ("crate", "model", "model", ImportKind::Import),
            ("crate::model", "Item", "Thing", ImportKind::Import),
            ("crate::model::Kind", "*", "*", ImportKind::Import),
            ("self::store", "Store", "Store", ImportKind::ReExport),
            ("self::store", "*", "store", ImportKind::Import),
            // `use super::*` inside `mod tests { .. }` means this file.
            ("self", "*", "*", ImportKind::Import),
        ]
    );

    let refs: Vec<(&str, RefKind, Option<&str>, Option<&str>)> = facts
        .refs
        .iter()
        .map(|r| {
            (
                r.name.as_str(),
                r.kind,
                r.receiver.as_deref(),
                r.owner.as_deref(),
            )
        })
        .collect();
    for expected in [
        ("Shop", RefKind::New, None, None),
        ("new", RefKind::Call, Some("Vec"), None),
        ("open", RefKind::Call, Some("Store"), None),
        ("count", RefKind::Call, Some("this.store"), None),
        ("helper", RefKind::Call, None, None),
        ("base", RefKind::Call, Some("this"), None),
        ("Describe", RefKind::Implements, None, Some("Shop")),
        ("label", RefKind::Call, Some("model"), None),
        ("count", RefKind::Call, Some("s"), None),
    ] {
        assert!(
            refs.contains(&expected),
            "missing reference {expected:?} in {refs:?}"
        );
    }

    let types: Vec<(&str, &str, bool)> = facts
        .var_types
        .iter()
        .map(|v| (v.name.as_str(), v.type_name.as_str(), v.field))
        .collect();
    assert_eq!(
        types,
        vec![
            ("items", "Vec", true),
            ("store", "Store", true),
            ("s", "call:Store::open", false)
        ]
    );
}

#[test]
#[allow(clippy::type_complexity)]
fn go_definitions_imports_and_references() {
    let source = r#"package shop

import (
	"fmt"
	st "example.com/x/store"
	_ "embed"
)

// Shop sells things.
type Shop struct {
	st.Base
	Inner
	store *st.Store
}

type Seller interface {
	Sell(item string) error
}

type Price float64

// NewShop makes a shop.
func NewShop() (*Shop, error) { return &Shop{}, nil }

func (s *Shop) Sell(item string) error {
	s.store.Save()
	s.audit()
	x, err := NewShop()
	fmt.Println(x, err)
	return nil
}

func (s *Shop) audit() {}
"#;
    let facts = extract(Grammar::Go, source).unwrap();
    assert_eq!(facts.package.as_deref(), Some("shop"));

    let defs: Vec<(&str, DefKind, Option<usize>, Option<&str>, Option<&str>)> = facts
        .defs
        .iter()
        .map(|d| {
            (
                d.name.as_str(),
                d.kind,
                d.parent,
                d.owner.as_deref(),
                d.returns.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        defs,
        vec![
            ("Shop", DefKind::Class, None, None, None),
            ("Seller", DefKind::Interface, None, None, None),
            ("Sell", DefKind::Method, Some(1), None, Some("error")),
            ("Price", DefKind::Type, None, None, None),
            ("NewShop", DefKind::Function, None, None, Some("Shop")),
            ("Sell", DefKind::Method, None, Some("Shop"), Some("error")),
            ("audit", DefKind::Method, None, Some("Shop"), None),
        ]
    );
    assert_eq!(facts.defs[0].doc.as_deref(), Some("Shop sells things."));
    assert_eq!(facts.defs[4].doc.as_deref(), Some("NewShop makes a shop."));
    assert_eq!(
        facts.defs[5].signature,
        "func (s *Shop) Sell(item string) error"
    );
    // Names that start with a capital letter can be used by other packages.
    assert!(facts.defs[5].exported && !facts.defs[6].exported);

    let imports: Vec<(&str, Vec<(&str, &str)>)> = facts
        .imports
        .iter()
        .map(|i| {
            (
                i.source.as_str(),
                i.names
                    .iter()
                    .map(|n| (n.name.as_str(), n.local.as_str()))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        imports,
        vec![
            ("fmt", vec![("*", "")]),
            ("example.com/x/store", vec![("*", "st")]),
            ("embed", vec![])
        ]
    );

    let refs: Vec<(&str, RefKind, Option<&str>)> = facts
        .refs
        .iter()
        .map(|r| (r.name.as_str(), r.kind, r.receiver.as_deref()))
        .collect();
    for expected in [
        ("Inner", RefKind::Extends, None),
        ("Shop", RefKind::New, None),
        ("Save", RefKind::Call, Some("this.store")),
        ("audit", RefKind::Call, Some("this")),
        ("NewShop", RefKind::Call, None),
        ("Println", RefKind::Call, Some("fmt")),
    ] {
        assert!(
            refs.contains(&expected),
            "missing reference {expected:?} in {refs:?}"
        );
    }

    let types: Vec<(&str, &str, bool)> = facts
        .var_types
        .iter()
        .map(|v| (v.name.as_str(), v.type_name.as_str(), v.field))
        .collect();
    for expected in [
        ("store", "st::Store", true),
        ("s", "Shop", false),
        ("item", "string", false),
        ("x", "call:NewShop", false),
    ] {
        assert!(
            types.contains(&expected),
            "missing type {expected:?} in {types:?}"
        );
    }
}

/// The description a file gives of itself, for each language.
#[test]
fn reads_the_comment_at_the_top_of_a_file() {
    let doc = |grammar: Grammar, source: &str| extract(grammar, source).unwrap().doc;

    // Rust marks a comment about the file with `//!`.
    let rust = "//! Reads the settings file.\n//! Second line.\n//!\n//! More detail that is left out.\n\nuse std::fs;\n\nfn load() {}\n";
    assert_eq!(
        doc(Grammar::Rust, rust).as_deref(),
        Some("Reads the settings file. Second line.")
    );

    // Python: the text literal that opens the module.
    let python = "\"\"\"Sends e-mail to customers.\n\nLonger text.\n\"\"\"\nimport os\n";
    assert_eq!(
        doc(Grammar::Python, python).as_deref(),
        Some("Sends e-mail to customers.")
    );

    // Go: the comment on the `package` line.
    let go = "// Package store saves carts to disk.\npackage store\n\nfunc Save() {}\n";
    assert_eq!(
        doc(Grammar::Go, go).as_deref(),
        Some("Package store saves carts to disk.")
    );

    // A license is skipped, the description after it is used.
    let typescript = "// Copyright 2026 Somebody. MIT License.\n\n// Draws the map on the screen.\n\nimport { a } from \"./a\";\n";
    assert_eq!(
        doc(Grammar::TypeScript, typescript).as_deref(),
        Some("Draws the map on the screen.")
    );

    // The comment on a function is that function's, not the file's.
    let on_function = "/** Adds two numbers. */\nexport function add(a: number, b: number) {\n  return a + b;\n}\n";
    let facts = extract(Grammar::TypeScript, on_function).unwrap();
    assert_eq!(facts.doc, None);
    assert_eq!(facts.defs[0].doc.as_deref(), Some("Adds two numbers."));

    // Notes for tools, and files without a comment, give nothing.
    assert_eq!(
        doc(
            Grammar::TypeScript,
            "/* eslint-disable no-console */\n\nconst a = 1;\n"
        ),
        None
    );
    assert_eq!(
        doc(Grammar::TypeScript, "\"use strict\";\nconst a = 1;\n"),
        None
    );
    assert_eq!(doc(Grammar::Python, "import os\n"), None);
}

#[test]
fn finds_awaited_generic_typescript_calls_and_counts_lines() {
    let source = r#"export async function load() {
  const a = await fetchItem<string>("/items");
  const b = await api.postJson<{ ok: boolean }>("/items");
  return [a, b];
}
"#;
    let facts = extract(Grammar::TypeScript, source).unwrap();
    assert_eq!(facts.loc, Some(5));
    let calls: Vec<(&str, Option<&str>)> = facts
        .refs
        .iter()
        .filter(|r| r.kind == RefKind::Call)
        .map(|r| (r.name.as_str(), r.receiver.as_deref()))
        .collect();
    assert!(calls.contains(&("fetchItem", None)), "{calls:?}");
    assert!(calls.contains(&("postJson", Some("api"))), "{calls:?}");
}

/// The data of a file as (name, shape, class it sits in).
fn data_of(facts: &FileFacts) -> Vec<(&str, DataShape, Option<&str>)> {
    facts
        .data
        .iter()
        .map(|d| {
            let class = d.parent.map(|p| facts.defs[p].name.as_str());
            (d.name.as_str(), d.shape, class)
        })
        .collect()
}

/// The uses of data as (function, `qualifier.name`, access), sorted.
fn uses_of(facts: &FileFacts) -> Vec<(&str, String, DataAccess)> {
    let mut uses: Vec<(&str, String, DataAccess)> = facts
        .data_uses
        .iter()
        .map(|u| {
            let name = match &u.qualifier {
                Some(q) => format!("{q}.{}", u.name),
                None => u.name.clone(),
            };
            (facts.defs[u.in_def.unwrap()].name.as_str(), name, u.access)
        })
        .collect();
    uses.sort();
    uses
}

#[test]
fn python_finds_module_data_and_who_reads_or_changes_it() {
    let source = r#"
from app import store
from app.cache import RECENT

# Every scan, by its id.
SCANS: dict[str, bytes] = {}
NAMES = ["a", "b"]
SEEN = set()
BY_KIND = defaultdict(list)
LIMIT = 10
TITLE = "Scans"
CLIENT = make_client()
NAMES = []

class Cache:
    items = {}
    size: list[int] = []

def create(scan_id, data):
    SCANS[scan_id] = data
    NAMES.append(scan_id)
    return len(SCANS)

def read(scan_id):
    return SCANS.get(scan_id), store.SAVED, RECENT[0], Cache.items

def shadowed(SCANS):
    SCANS[1] = 2

def assigns_a_local():
    NAMES = []
    NAMES.append(1)

def rebinds():
    global SEEN
    SEEN = set()

def deletes(key):
    del BY_KIND[key]
    Cache.items[key] = 1

def outer():
    SEEN = set()
    def inner():
        SEEN.add(1)
    return inner

LIMIT_TIMES_TWO = LIMIT * 2
"#;
    let facts = extract(Grammar::Python, source).unwrap();
    assert_eq!(
        data_of(&facts),
        vec![
            ("SCANS", DataShape::Collection, None),
            ("NAMES", DataShape::Collection, None),
            ("SEEN", DataShape::Collection, None),
            ("BY_KIND", DataShape::Collection, None),
            ("items", DataShape::Collection, Some("Cache")),
        ],
        "numbers, texts and values made by a call are settings or unknown; \
         a typed field in a class body belongs to each object"
    );
    let scans = &facts.data[0];
    assert_eq!(scans.signature, "SCANS: dict[str, bytes] = {}");
    assert_eq!(scans.doc.as_deref(), Some("Every scan, by its id."));
    assert_eq!((scans.start_line, scans.end_line), (6, 6));

    use DataAccess::{Change, Read, Write};
    assert_eq!(
        uses_of(&facts),
        vec![
            ("create", "NAMES".to_string(), Change),
            ("create", "SCANS".to_string(), Read),
            ("create", "SCANS".to_string(), Write),
            ("deletes", "BY_KIND".to_string(), Write),
            ("deletes", "Cache.items".to_string(), Write),
            ("read", "Cache.items".to_string(), Read),
            ("read", "RECENT".to_string(), Read),
            ("read", "SCANS".to_string(), Read),
            // An imported name may be data of another file: the linker
            // finds out.
            ("read", "store".to_string(), Read),
            ("read", "store.SAVED".to_string(), Read),
            ("rebinds", "SEEN".to_string(), Write),
        ],
        "a parameter, a local or a closure's variable of the same name is not the data"
    );
}

#[test]
fn typescript_finds_module_data_and_class_statics() {
    let source = r#"
import { cache } from "./cache";
import * as store from "./store";

export const scans: Record<string, Scan> = {};
const queue = [] as Scan[];
const byId = new Map<string, Scan>();
let count = 0;
const name = "scans";
const api = { list: () => fetch("/scans") };
const client = makeClient();

class Registry {
  static entries = new Set<string>();
  items = [];
}

export function add(id: string, scan: Scan) {
  scans[id] = scan;
  byId.set(id, scan);
  queue.push(scan);
  Registry.entries.add(id);
  cache.clear();
}

function read(id: string) {
  return [scans[id], byId.get(id), store.saved, queue.length, { queue }];
}

function local() {
  const byId = new Map();
  byId.set(1, 2);
  delete scans["a"];
}

const handler = (queue: Scan[]) => queue.push(1);
"#;
    let facts = extract(Grammar::TypeScript, source).unwrap();
    assert_eq!(
        data_of(&facts),
        vec![
            ("scans", DataShape::Object, None),
            ("queue", DataShape::Collection, None),
            ("byId", DataShape::Collection, None),
            ("entries", DataShape::Collection, Some("Registry")),
        ],
        "numbers, texts, objects of functions and values made by a call are not data"
    );
    assert!(facts.data[0].exported && !facts.data[1].exported);

    use DataAccess::{Change, Read, Write};
    assert_eq!(
        uses_of(&facts),
        vec![
            ("add", "Registry.entries".to_string(), Change),
            ("add", "byId".to_string(), Change),
            ("add", "cache".to_string(), Change),
            ("add", "queue".to_string(), Change),
            ("add", "scans".to_string(), Write),
            ("local", "scans".to_string(), Write),
            ("read", "byId".to_string(), Read),
            ("read", "queue".to_string(), Read),
            ("read", "scans".to_string(), Read),
            ("read", "store".to_string(), Read),
            ("read", "store.saved".to_string(), Read),
        ]
    );
}

#[test]
fn go_finds_package_data_and_who_reads_or_changes_it() {
    let source = r#"
package store

import "example.com/app/cache"

var users = map[string]User{}
var (
    queue []Job
    byName sync.Map
    current = &Config{Port: 1}
    limit = 10
    title = "store"
    made = NewThing()
    ids = make(map[int]string)
)

func Add(name string, user User) {
    users[name] = user
    queue = append(queue, Job{})
    byName.Store(name, user)
    delete(ids, 1)
    cache.Items[name] = 1
}

func Get(name string) User {
    port := current.Port
    _ = port
    _ = Config{users: 1}
    return users[name]
}

func Local(users map[string]User) {
    users["a"] = User{}
    for limit, queue := range ids {
        _ = queue
    }
}
"#;
    let facts = extract(Grammar::Go, source).unwrap();
    assert_eq!(
        data_of(&facts),
        vec![
            ("users", DataShape::Collection, None),
            ("queue", DataShape::Collection, None),
            ("byName", DataShape::Collection, None),
            ("current", DataShape::Object, None),
            ("ids", DataShape::Collection, None),
        ]
    );

    use DataAccess::{Change, Read, Write};
    let uses: Vec<(&str, String, DataAccess)> = uses_of(&facts)
        .into_iter()
        .filter(|(_, name, _)| {
            ["users", "queue", "byName", "current", "ids", "cache.Items"].contains(&name.as_str())
        })
        .collect();
    assert_eq!(
        uses,
        vec![
            ("Add", "byName".to_string(), Change),
            ("Add", "cache.Items".to_string(), Write),
            ("Add", "ids".to_string(), Write),
            ("Add", "queue".to_string(), Read),
            ("Add", "queue".to_string(), Write),
            ("Add", "users".to_string(), Write),
            ("Get", "current".to_string(), Read),
            ("Get", "users".to_string(), Read),
            ("Local", "ids".to_string(), Read),
        ],
        "a parameter or a loop variable of the same name is not the data, \
         and a key in a struct literal is a field's name"
    );
}

#[test]
fn rust_finds_statics_and_constant_collections() {
    let source = r#"
use crate::names::{RESERVED, lookup};

/// Every scan, by its id.
static SCANS: Mutex<Vec<String>> = Mutex::new(Vec::new());
const WORDS: &[&str] = &["a", "b"];
const DEFAULT: Style = Style { size: 1 };
const LIMIT: usize = 10;
const MAGIC: &[u8] = b"und";
static NAME: &str = "und";

fn add(scan: String) {
    SCANS.lock().unwrap().push(scan);
    if WORDS.contains(&"a") || RESERVED.len() > 0 {
        println!("{}", DEFAULT.size);
    }
}

fn local(WORDS: &[&str]) -> usize {
    let SCANS = 1;
    SCANS + WORDS.len()
}

fn count() -> usize {
    SCANS.lock().unwrap().len()
}
"#;
    let facts = extract(Grammar::Rust, source).unwrap();
    assert_eq!(
        data_of(&facts),
        vec![
            ("SCANS", DataShape::Collection, None),
            ("WORDS", DataShape::Collection, None),
            ("DEFAULT", DataShape::Object, None),
        ],
        "numbers, texts and bytes written as text are not data"
    );
    assert_eq!(facts.data[0].doc.as_deref(), Some("Every scan, by its id."));

    use DataAccess::{Change, Read};
    assert_eq!(
        uses_of(&facts),
        vec![
            ("add", "DEFAULT".to_string(), Read),
            ("add", "RESERVED".to_string(), Read),
            ("add", "SCANS".to_string(), Change),
            ("add", "WORDS".to_string(), Read),
            ("count", "SCANS".to_string(), Read),
        ]
    );
}

/// The commands of a file as `name line handler`, where the handler is
/// `def:<name>` or `call:<qualifier>::<name>`.
fn commands(grammar: Grammar, source: &str) -> (Vec<String>, u32) {
    let path = if grammar == Grammar::Go {
        "cmd/x.go"
    } else {
        "x"
    };
    let (mut listed, left_out) = package_commands(grammar, &[(path, source)]);
    let listed = listed.remove(path).unwrap_or_default();
    (listed, left_out)
}

/// The commands of several files of one project, as `name line handler`
/// for each path, and how many were left out in all.
fn package_commands(
    grammar: Grammar,
    sources: &[(&str, &str)],
) -> (std::collections::BTreeMap<String, Vec<String>>, u32) {
    let facts: Vec<(String, FileFacts)> = sources
        .iter()
        .map(|(path, source)| (path.to_string(), extract(grammar, source).unwrap()))
        .collect();
    let joined = crate::commands::by_file(&facts);
    let reversed: Vec<(String, FileFacts)> = facts.iter().rev().cloned().collect();
    assert_eq!(
        joined,
        crate::commands::by_file(&reversed),
        "the same whatever order the files are read in"
    );
    let mut listed = std::collections::BTreeMap::new();
    let mut left_out = 0;
    for (path, found) in joined {
        let facts = &facts.iter().find(|(p, _)| *p == path).unwrap().1;
        left_out += found.left_out;
        if !found.commands.is_empty() {
            listed.insert(path, describe(facts, &found.commands));
        }
    }
    (listed, left_out)
}

fn describe(facts: &FileFacts, commands: &[crate::model::CliCommand]) -> Vec<String> {
    commands
        .iter()
        .map(|command| {
            let handler = match &command.handler {
                CommandHandler::Def(def) => format!("def:{}", facts.defs[*def].name),
                CommandHandler::Inline {
                    def,
                    first_line,
                    last_line,
                } => {
                    let around = def.map_or("(file)", |def| facts.defs[def].name.as_str());
                    format!("in:{around}:{first_line}-{last_line}")
                }
                CommandHandler::Named {
                    name, qualifier, ..
                } => match qualifier {
                    Some(qualifier) => format!("call:{qualifier}::{name}"),
                    None => format!("call:{name}"),
                },
            };
            format!("{} {} {handler}", command.name, command.line)
        })
        .collect()
}

#[test]
fn clap_derive_names_follow_rename_rules_and_self_arms() {
    let source = r#"
use clap::Subcommand;

#[derive(Subcommand)]
#[command(rename_all = "snake_case")]
enum Command {
    EnrichPlan,
    #[command(name = "ls")]
    ListAll,
    #[command(name = NAME)]
    Hidden,
    Twice,
}

impl Command {
    fn run(self) -> Result<()> {
        match self {
            Self::EnrichPlan => plan::make(),
            Self::ListAll => { list(); Ok(()) }
            Self::Hidden => hidden(),
            Self::Twice => once(),
        }
    }
    fn again(&self) {
        match self {
            Command::Twice => twice(),
            _ => {}
        }
    }
    fn label(&self) -> &str {
        match self {
            Command::EnrichPlan => "plan",
            _ => "other",
        }
    }
}
"#;
    let (listed, left_out) = commands(Grammar::Rust, source);
    assert_eq!(listed, ["enrich_plan 7 call:plan::make", "ls 9 call:list"]);
    // A name from a constant, and a command picked by two `match`es.
    assert_eq!(left_out, 2);
}

#[test]
fn clap_builder_commands_lead_to_the_arm_that_picks_them() {
    let source = r#"
use clap::Command;

fn cli() -> Command {
    Command::new("tool")
        .subcommand(Command::new("scan").about("Read the code."))
        .subcommand(
            Command::new("remote")
                .subcommand(Command::new("add"))
                .subcommand(Command::new(name)),
        )
}

fn main() {
    let matches = cli().get_matches();
    match matches.subcommand() {
        Some(("scan", sub)) => scan::run(sub),
        Some(("remote", sub)) => {
            if let Some(m) = sub.subcommand_matches("add") {
                remote_add(m);
            }
        }
        _ => {}
    }
}
"#;
    let (listed, left_out) = commands(Grammar::Rust, source);
    assert_eq!(
        listed,
        ["scan 6 call:scan::run", "remote add 9 call:remote_add"]
    );
    assert_eq!(left_out, 1);
}

#[test]
fn argparse_commands_need_a_name_and_a_func() {
    let source = r#"
import argparse
from tool import handlers

def scan(args):
    pass

def build(subparsers):
    subparsers.add_parser("lost").set_defaults(func=scan)

def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers()
    commands.add_parser("scan").set_defaults(func=scan)
    remote = commands.add_parser("remote")
    remote_commands = remote.add_subparsers()
    add = remote_commands.add_parser("add")
    add.set_defaults(func=handlers.remote_add)
    commands.add_parser(f"x{1}").set_defaults(func=scan)
    commands.add_parser("quiet")
"#;
    let (listed, left_out) = commands(Grammar::Python, source);
    assert_eq!(
        listed,
        [
            "scan 14 def:scan",
            "remote add 17 call:handlers::remote_add"
        ]
    );
    // Under subparsers handed in from elsewhere, an f-string name, and a
    // parser with no `func`.
    assert_eq!(left_out, 3);
}

#[test]
fn click_and_typer_commands_are_their_functions() {
    let source = r#"
import click
import typer

@click.group()
def cli():
    pass

@cli.group()
def remote():
    pass

@remote.command()
def add_url():
    pass

@cli.command()
def sync_cmd():
    pass

@click.command(name="prune")
def prune_old():
    pass

cli.add_command(prune_old)

app = typer.Typer()
pins = typer.Typer()
app.add_typer(pins, name="pin")

@app.command()
def show_all():
    pass

@pins.command("rm")
def remove():
    pass
"#;
    let (listed, left_out) = commands(Grammar::Python, source);
    assert_eq!(
        listed,
        [
            "remote add-url 14 def:add_url",
            "prune 22 def:prune_old",
            "show-all 32 def:show_all",
            "pin rm 36 def:remove",
        ]
    );
    // `sync_cmd` is `sync-cmd` before click 8.2 and `sync` after it.
    assert_eq!(left_out, 1);
}

#[test]
fn a_typer_app_with_one_command_runs_it_without_a_name() {
    let source = r#"
import typer

app = typer.Typer()

@app.command()
def main(name: str):
    print(name)
"#;
    let (listed, left_out) = commands(Grammar::Python, source);
    assert!(listed.is_empty(), "{listed:?}");
    assert_eq!(left_out, 1);
}

#[test]
fn clap_derive_splits_names_like_clap() {
    let source = r#"
#[derive(Subcommand)]
enum Command {
    HTTPServer,
    PromptPack,
    V2Import,
}

fn main() {
    match Cli::parse().command {
        Command::HTTPServer => serve(),
        Command::PromptPack => prompt(),
        Command::V2Import => import(),
    }
}
"#;
    let (listed, _) = commands(Grammar::Rust, source);
    assert_eq!(
        listed,
        [
            "http-server 4 call:serve",
            "prompt-pack 5 call:prompt",
            "v2-import 6 call:import",
        ]
    );
}

#[test]
fn commander_commands_nest_through_names() {
    let source = r#"
import { program } from "commander";
import { pull } from "./pull";

const remote = program.command("remote").description("Other copies.");
remote.command("add <url>").action(async (url) => {
  await pull(url);
});
remote.command("rm").action(handlers.remove);
program.command("serve", "Run from its own file.");
program.command("quiet");
other.command("lost").action(pull);
"#;
    let (listed, left_out) = commands(Grammar::TypeScript, source);
    assert_eq!(
        listed,
        [
            "remote add 6 in:(file):6-8",
            "remote rm 9 call:handlers::remove"
        ]
    );
    // A command with no action, and one of an object we cannot see.
    // (`.command("serve", "..")` runs another file: not commander's
    // form, and yargs' check counts it as it has no handler.)
    assert_eq!(left_out, 2);
}

#[test]
fn yargs_commands_nest_through_builders() {
    let source = r#"
import yargs from "yargs";

function list() {}

yargs(process.argv.slice(2))
  .command("remote", "Other copies.", (y) =>
    y.command(["add <url>", "a"], "Add one.", () => {}, (argv) => {
      list();
    }),
  )
  .command({ command: "list", describe: "All.", handler: list })
  .command("$0", "The default.", () => {}, list)
  .command("about", "No handler.")
  .parse();
"#;
    let (listed, left_out) = commands(Grammar::TypeScript, source);
    assert_eq!(listed, ["remote add 8 in:(file):8-10", "list 12 def:list"]);
    assert_eq!(left_out, 2);
}

#[test]
fn cobra_commands_nest_and_need_their_parent_in_the_package() {
    let source = r#"
package cmd

import "github.com/spf13/cobra"

var rootCmd = &cobra.Command{Use: "tool"}

var remoteCmd = &cobra.Command{Use: "remote"}

func init() {
	addCmd := &cobra.Command{Use: "add <url>", RunE: remote.Add}
	remoteCmd.AddCommand(addCmd)
	rootCmd.AddCommand(remoteCmd)
	otherCmd.AddCommand(&cobra.Command{Use: "lost", Run: lost})
}

func Execute() error {
	return rootCmd.Execute()
}
"#;
    let (listed, left_out) = commands(Grammar::Go, source);
    assert_eq!(listed, ["remote add 11 call:remote::Add"]);
    // Added to a command that no file of the package defines.
    assert_eq!(left_out, 1);
}

#[test]
fn a_cobra_command_added_nowhere_is_counted() {
    let source = r#"
package cmd

import "github.com/spf13/cobra"

var scanCmd = &cobra.Command{Use: "scan", RunE: runScan}

func runScan(cmd *cobra.Command, args []string) error { return nil }
"#;
    let (listed, left_out) = commands(Grammar::Go, source);
    assert!(listed.is_empty(), "{listed:?}");
    assert_eq!(left_out, 1);
}

#[test]
fn cobra_commands_spread_over_the_files_of_a_package_are_joined() {
    // The layout `cobra-cli` makes: the program's command in `root.go`,
    // one file for each command, added to its parent in `init`.
    let root = r#"
package cmd

import "github.com/spf13/cobra"

var rootCmd = &cobra.Command{Use: "tool"}

func Execute() error {
	return rootCmd.Execute()
}
"#;
    let remote = r#"
package cmd

import "github.com/spf13/cobra"

var remoteCmd = &cobra.Command{Use: "remote"}

func init() {
	rootCmd.AddCommand(remoteCmd)
}
"#;
    let remote_add = r#"
package cmd

import "github.com/spf13/cobra"

var remoteAddCmd = &cobra.Command{
	Use:  "add <url>",
	RunE: addRemote,
}

func init() {
	remoteCmd.AddCommand(remoteAddCmd)
}

func addRemote(cmd *cobra.Command, args []string) error { return nil }
"#;
    let version = r#"
package cmd

import "github.com/spf13/cobra"

func newVersionCmd() *cobra.Command {
	return &cobra.Command{Use: "version", Run: printVersion}
}

func init() {
	rootCmd.AddCommand(newVersionCmd())
}
"#;
    // Another package in the same folder: its names are its own.
    let other = r#"
package tools

import "github.com/spf13/cobra"

var lostCmd = &cobra.Command{Use: "lost", Run: lost}

func init() {
	rootCmd.AddCommand(lostCmd)
}
"#;
    // A test makes a program of its own; Go never builds it into the tool.
    let test = r#"
package cmd

import "github.com/spf13/cobra"

func TestRoot(t *testing.T) {
	root := &cobra.Command{Use: "test"}
	root.AddCommand(&cobra.Command{Use: "one", Run: one})
}
"#;
    // Two functions that both call their command `cmd`; one makes two
    // commands and gives back the one it adds the other to.
    let config = r#"
package cmd

import "github.com/spf13/cobra"

func newConfigCmd() *cobra.Command {
	cmd := &cobra.Command{Use: "config"}
	show := &cobra.Command{Use: "show", RunE: showConfig}
	cmd.AddCommand(show)
	return cmd
}

func newResetCmd() *cobra.Command {
	cmd := &cobra.Command{Use: "reset", RunE: resetConfig}
	return cmd
}

func init() {
	rootCmd.AddCommand(newConfigCmd(), newResetCmd())
}
"#;
    // Never added, in a package with a program command: counted.
    let stray = r#"
package cmd

import "github.com/spf13/cobra"

var strayCmd = &cobra.Command{Use: "stray", Run: stray}
"#;
    let (listed, left_out) = package_commands(
        Grammar::Go,
        &[
            ("cmd/root.go", root),
            ("cmd/remote.go", remote),
            ("cmd/remote_add.go", remote_add),
            ("cmd/version.go", version),
            ("cmd/tools.go", other),
            ("cmd/root_test.go", test),
            ("cmd/config.go", config),
            ("cmd/stray.go", stray),
        ],
    );
    let listed: Vec<String> = listed
        .into_iter()
        .flat_map(|(path, found)| found.into_iter().map(move |c| format!("{path}: {c}")))
        .collect();
    assert_eq!(
        listed,
        [
            "cmd/config.go: config show 8 call:showConfig",
            "cmd/config.go: reset 14 call:resetConfig",
            "cmd/remote_add.go: remote add 6 def:addRemote",
            "cmd/version.go: version 7 call:printVersion",
        ]
    );
    // `lostCmd`: no `rootCmd` in its package. `strayCmd`: added nowhere.
    assert_eq!(left_out, 2);
}

#[test]
fn a_cobra_name_two_files_define_is_not_followed() {
    // One file for Linux, one for Windows, both with `var shellCmd`.
    let root = r#"
package cmd

import "github.com/spf13/cobra"

var rootCmd = &cobra.Command{Use: "tool"}

var listCmd = &cobra.Command{Use: "list", Run: list}

func init() {
	rootCmd.AddCommand(listCmd, shellCmd)
}

func Execute() error {
	return rootCmd.Execute()
}

func list(cmd *cobra.Command, args []string) {}
"#;
    let shell = |word: &str| {
        format!(
            r#"
package cmd

import "github.com/spf13/cobra"

var shellCmd = &cobra.Command{{Use: "{word}", Run: shell}}

func shell(cmd *cobra.Command, args []string) {{}}
"#
        )
    };
    let (linux, windows) = (shell("sh"), shell("cmd"));
    let (listed, left_out) = package_commands(
        Grammar::Go,
        &[
            ("cmd/root.go", root),
            ("cmd/shell_linux.go", &linux),
            ("cmd/shell_windows.go", &windows),
        ],
    );
    assert_eq!(
        listed.into_iter().collect::<Vec<_>>(),
        [(
            "cmd/root.go".to_string(),
            vec!["list 8 def:list".to_string()]
        )]
    );
    assert_eq!(left_out, 2);
}

#[test]
fn extracts_java_classes_interfaces_enums_methods_imports_and_calls() {
    let source = r#"
package com.acme.shop;

import com.acme.pay.Card;
import java.util.List;

public interface Payable {
    void charge(int amount);
}

public enum Status { OPEN, PAID }

public class OrderService implements Payable {
    private Card card;

    public OrderService(Card card) {
        this.card = card;
    }

    public void charge(int amount) {
        Card local = new Card();
        this.card.authorize(amount);
        local.authorize(amount);
    }
}
"#;
    let facts = extract(Grammar::Java, source).unwrap();
    assert_eq!(facts.package.as_deref(), Some("com.acme.shop"));
    let def_names: Vec<&str> = facts.defs.iter().map(|d| d.name.as_str()).collect();
    assert!(def_names.contains(&"Payable"), "{def_names:?}");
    assert!(def_names.contains(&"Status"), "{def_names:?}");
    assert!(def_names.contains(&"OrderService"), "{def_names:?}");
    assert!(def_names.contains(&"charge"), "{def_names:?}");
    let import_sources: Vec<&str> = facts.imports.iter().map(|i| i.source.as_str()).collect();
    assert_eq!(import_sources, ["com.acme.pay.Card", "java.util.List"]);
    assert!(facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Implements && r.name == "Payable"));
    assert!(facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::New && r.name == "Card"));
    assert!(facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Call && r.name == "authorize"));
}

#[test]
fn extracts_c_and_cpp_functions_structs_classes_namespaces_includes_and_calls() {
    let c_src = r#"
#include "util.h"
#include <stdio.h>

struct Packet {
    int size;
};

int *alloc_packet(int size) {
    return make_buf(size);
}
"#;
    let c_facts = extract(Grammar::C, c_src).unwrap();
    let c_defs: Vec<&str> = c_facts.defs.iter().map(|d| d.name.as_str()).collect();
    assert!(c_defs.contains(&"Packet"), "{c_defs:?}");
    assert!(c_defs.contains(&"alloc_packet"), "{c_defs:?}");
    let c_imports: Vec<&str> = c_facts.imports.iter().map(|i| i.source.as_str()).collect();
    assert_eq!(c_imports, ["util.h", "<stdio.h>"]);
    assert!(c_facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Call && r.name == "make_buf"));

    let cpp_src = r#"
#include "cart.hpp"
#include <vector>

namespace shop {
class Cart {
public:
    void add(int id);
};

void Cart::add(int id) {
    save_item(id);
}
}
"#;
    let cpp_facts = extract(Grammar::Cpp, cpp_src).unwrap();
    let cpp_defs: Vec<&str> = cpp_facts.defs.iter().map(|d| d.name.as_str()).collect();
    assert!(cpp_defs.contains(&"shop"), "{cpp_defs:?}");
    assert!(cpp_defs.contains(&"Cart"), "{cpp_defs:?}");
    assert!(cpp_defs.contains(&"add"), "{cpp_defs:?}");
    assert!(cpp_facts
        .defs
        .iter()
        .any(|d| d.name == "add" && d.owner.as_deref() == Some("Cart")));
    assert_eq!(
        cpp_facts
            .imports
            .iter()
            .map(|i| i.source.as_str())
            .collect::<Vec<_>>(),
        ["cart.hpp", "<vector>"]
    );
    assert!(cpp_facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Call && r.name == "save_item"));
}

#[test]
fn extracts_csharp_classes_interfaces_records_methods_and_usings() {
    let source = r#"
using System;
using MyApp.Billing;

namespace MyApp.Orders;

public interface IOrderRepo {
    void Save();
}

public record OrderId(int Value);

public class OrderService : IOrderRepo {
    public void Save() {
        var inv = new Invoice();
        inv.Send();
    }
}
"#;
    let facts = extract(Grammar::CSharp, source).unwrap();
    assert_eq!(facts.package.as_deref(), Some("MyApp.Orders"));
    let defs: Vec<&str> = facts.defs.iter().map(|d| d.name.as_str()).collect();
    assert!(defs.contains(&"IOrderRepo"), "{defs:?}");
    assert!(defs.contains(&"OrderId"), "{defs:?}");
    assert!(defs.contains(&"OrderService"), "{defs:?}");
    assert!(defs.contains(&"Save"), "{defs:?}");
    let imports: Vec<&str> = facts.imports.iter().map(|i| i.source.as_str()).collect();
    assert_eq!(imports, ["System", "MyApp.Billing"]);
    assert!(facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::New && r.name == "Invoice"));
    assert!(facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Call && r.name == "Send"));
}

#[test]
fn extracts_ruby_classes_modules_methods_requires_and_calls() {
    let source = r#"
require "json"
require_relative "pricing"

module Billing
  class Invoice < BaseDoc
    def total
      Pricing.compute(10)
    end
  end
end
"#;
    let facts = extract(Grammar::Ruby, source).unwrap();
    let defs: Vec<&str> = facts.defs.iter().map(|d| d.name.as_str()).collect();
    assert!(defs.contains(&"Billing"), "{defs:?}");
    assert!(defs.contains(&"Invoice"), "{defs:?}");
    assert!(defs.contains(&"total"), "{defs:?}");
    let imports: Vec<&str> = facts.imports.iter().map(|i| i.source.as_str()).collect();
    assert_eq!(imports, ["json", "./pricing"]);
    assert!(facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Extends && r.name == "BaseDoc"));
    assert!(facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Call && r.name == "compute"));
}

#[test]
fn extracts_php_classes_interfaces_traits_methods_namespaces_and_uses() {
    let source = r#"<?php
namespace App\Services;

use App\Models\User;
require_once './helpers.php';

interface Mailer {
    public function send(User $u);
}

trait Auditable {
    public function logAudit() {}
}

class WelcomeService implements Mailer {
    public function send(User $u) {
        $other = new User();
        format_email($other);
    }
}
"#;
    let facts = extract(Grammar::Php, source).unwrap();
    assert_eq!(facts.package.as_deref(), Some("App\\Services"));
    let defs: Vec<&str> = facts.defs.iter().map(|d| d.name.as_str()).collect();
    assert!(defs.contains(&"Mailer"), "{defs:?}");
    assert!(defs.contains(&"Auditable"), "{defs:?}");
    assert!(defs.contains(&"WelcomeService"), "{defs:?}");
    assert!(defs.contains(&"send"), "{defs:?}");
    let imports: Vec<&str> = facts.imports.iter().map(|i| i.source.as_str()).collect();
    assert_eq!(imports, ["App\\Models\\User", "./helpers.php"]);
    assert!(facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::New && r.name == "User"));
    assert!(facts
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Call && r.name == "format_email"));
}

#[test]
fn extracts_swift_and_kotlin_types_methods_imports_and_calls() {
    let swift_src = r#"
import Foundation
import CoreKit

protocol Greeter {
    func greet() -> String
}

class AppGreeter: Greeter {
    func greet() -> String {
        return makeGreeting()
    }
}
"#;
    let swift = extract(Grammar::Swift, swift_src).unwrap();
    let swift_defs: Vec<&str> = swift.defs.iter().map(|d| d.name.as_str()).collect();
    assert!(swift_defs.contains(&"Greeter"), "{swift_defs:?}");
    assert!(swift_defs.contains(&"AppGreeter"), "{swift_defs:?}");
    assert!(swift_defs.contains(&"greet"), "{swift_defs:?}");
    assert_eq!(
        swift
            .imports
            .iter()
            .map(|i| i.source.as_str())
            .collect::<Vec<_>>(),
        ["Foundation", "CoreKit"]
    );
    assert!(swift
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Call && r.name == "makeGreeting"));

    let kotlin_src = r#"
package com.acme.app

import com.acme.core.Store

class Runner {
    fun run(store: Store) {
        store.flush()
    }
}
"#;
    let kotlin = extract(Grammar::Kotlin, kotlin_src).unwrap();
    assert_eq!(kotlin.package.as_deref(), Some("com.acme.app"));
    let kt_defs: Vec<&str> = kotlin.defs.iter().map(|d| d.name.as_str()).collect();
    assert!(kt_defs.contains(&"Runner"), "{kt_defs:?}");
    assert!(kt_defs.contains(&"run"), "{kt_defs:?}");
    assert_eq!(
        kotlin
            .imports
            .iter()
            .map(|i| i.source.as_str())
            .collect::<Vec<_>>(),
        ["com.acme.core.Store"]
    );
    assert!(kotlin
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Call && r.name == "flush"));
}

#[test]
fn extracts_vue_and_svelte_scripts_with_exact_line_offsets_and_template_components() {
    let vue_src = "<template>\n  <div>\n    <PriceTag />\n  </div>\n</template>\n\n<script setup lang=\"ts\">\nimport PriceTag from './PriceTag.vue';\nimport { formatPrice } from './money';\n\nfunction computeTotal(n: number): string {\n  return formatPrice(n);\n}\n</script>\n";
    let vue = extract(Grammar::Vue, vue_src).unwrap();
    assert_eq!(vue.imports.len(), 2);
    assert_eq!(vue.imports[0].source, "./PriceTag.vue");
    assert_eq!(vue.imports[0].line, 8);
    assert_eq!(vue.imports[1].source, "./money");
    assert_eq!(vue.imports[1].line, 9);
    let func = vue
        .defs
        .iter()
        .find(|d| d.name == "computeTotal")
        .expect("computeTotal");
    assert_eq!(func.start_line, 11);
    assert_eq!(func.end_line, 13);
    assert!(vue
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Jsx && r.name == "PriceTag" && r.line == 3));

    let svelte_src = "<script lang=\"ts\">\n  import Card from './Card.svelte';\n  export function refresh() {}\n</script>\n\n<main>\n  <Card />\n</main>\n";
    let svelte = extract(Grammar::Svelte, svelte_src).unwrap();
    assert_eq!(svelte.imports[0].source, "./Card.svelte");
    assert_eq!(svelte.imports[0].line, 2);
    let refresh = svelte
        .defs
        .iter()
        .find(|d| d.name == "refresh")
        .expect("refresh");
    assert_eq!(refresh.start_line, 3);
    assert!(svelte
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Jsx && r.name == "Card" && r.line == 7));
}

#[test]
fn extracts_astro_frontmatter_and_client_script_with_exact_line_offsets() {
    let astro_src = "---\nimport Layout from '../layouts/Layout.astro';\nimport { loadPosts } from '../lib/posts';\n\nfunction formatTitle(s: string) {\n  return s.trim();\n}\nconst posts = loadPosts();\n---\n\n<Layout>\n  <h1>{formatTitle('Home')}</h1>\n  <HeroBanner />\n</Layout>\n\n<script>\nimport { trackView } from '../lib/analytics';\nfunction initPage() {\n  trackView();\n}\n</script>\n";
    let astro = extract(Grammar::Astro, astro_src).unwrap();
    let import_sources: Vec<(&str, u32)> = astro
        .imports
        .iter()
        .map(|i| (i.source.as_str(), i.line))
        .collect();
    assert_eq!(
        import_sources,
        [
            ("../layouts/Layout.astro", 2),
            ("../lib/posts", 3),
            ("../lib/analytics", 17),
        ]
    );
    let fmt = astro
        .defs
        .iter()
        .find(|d| d.name == "formatTitle")
        .expect("formatTitle");
    assert_eq!(fmt.start_line, 5);
    assert_eq!(fmt.end_line, 7);
    let init = astro
        .defs
        .iter()
        .find(|d| d.name == "initPage")
        .expect("initPage");
    assert_eq!(init.start_line, 18);
    assert_eq!(init.end_line, 20);
    assert!(astro
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Jsx && r.name == "Layout" && r.line == 11));
    assert!(astro
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Jsx && r.name == "HeroBanner" && r.line == 13));
}

#[test]
fn sfc_extractors_handle_multibyte_utf8_characters_without_panicking() {
    let astro_src = "---\nimport Footer from '../components/Footer.astro';\nconst label = \"© 2026 · Built with — “love” ↗\";\n---\n<!-- © comment — “note” ↗ -->\n<Footer>\n  <p>© 2026 · Understand Anything — “docs” ↗</p>\n</Footer>\n<script>\nconst arrow = \"↗\";\nexport function copyNotice() { return arrow; }\n</script>\n<style>.note::after { content: \"—\"; }</style>\n";
    let astro = extract(Grammar::Astro, astro_src).unwrap();
    assert_eq!(astro.imports.len(), 1);
    assert_eq!(astro.imports[0].source, "../components/Footer.astro");
    assert!(astro.defs.iter().any(|d| d.name == "copyNotice"));
    assert!(astro
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Jsx && r.name == "Footer"));

    let vue_src = "<template><p>© · — “Vue” ↗</p><HeroCard /></template>\n<script setup lang=\"ts\">\nimport HeroCard from './HeroCard.vue';\n</script>\n";
    let vue = extract(Grammar::Vue, vue_src).unwrap();
    assert_eq!(vue.imports[0].source, "./HeroCard.vue");
    assert!(vue
        .refs
        .iter()
        .any(|r| r.kind == RefKind::Jsx && r.name == "HeroCard"));
}

#[test]
fn extracts_sql_tables_views_functions_indexes_and_references() {
    let sql_src = r#"-- Core commerce schema.

-- Registered accounts.
CREATE TABLE public.users (
    id BIGSERIAL PRIMARY KEY,
    email TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS orders (
    id BIGSERIAL PRIMARY KEY,
    user_id BIGINT REFERENCES public.users(id)
);

CREATE OR REPLACE VIEW active_orders AS
SELECT o.id, u.email
FROM orders o
JOIN users u ON u.id = o.user_id;

CREATE INDEX idx_orders_user ON orders(user_id);

CREATE OR REPLACE FUNCTION count_orders() RETURNS BIGINT AS $$
    SELECT count(*) FROM orders;
$$ LANGUAGE sql;

ALTER TABLE orders ADD COLUMN total INT;
"#;
    let facts = extract(Grammar::Sql, sql_src).unwrap();
    assert_eq!(facts.doc.as_deref(), Some("Core commerce schema."));
    let defs: Vec<(&str, DefKind)> = facts
        .defs
        .iter()
        .map(|d| (d.name.as_str(), d.kind))
        .collect();
    assert_eq!(
        defs,
        [
            ("users", DefKind::Class),
            ("orders", DefKind::Class),
            ("active_orders", DefKind::Interface),
            ("idx_orders_user", DefKind::Type),
            ("count_orders", DefKind::Function),
        ]
    );
    assert_eq!(facts.defs[0].doc.as_deref(), Some("Registered accounts."));
    assert!(facts
        .refs
        .iter()
        .any(|r| r.name == "users" && r.kind == RefKind::Extends));
    assert!(facts
        .refs
        .iter()
        .any(|r| r.name == "orders" && r.kind == RefKind::Call));
}
