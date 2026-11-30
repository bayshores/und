use super::extract;
use crate::lang::Grammar;
use crate::model::{DefKind, ImportKind, RefKind};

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
