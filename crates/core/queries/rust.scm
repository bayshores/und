; What we pick out of a Rust file. The capture names (@def.class,
; @ref.call, ...) are explained in `src/extract/mod.rs`.

; ---- definitions ----

(function_item name: (identifier) @name) @def.function

; Functions inside `impl Type { ... }` are methods of that type.
(impl_item
  body: (declaration_list
    (function_item name: (identifier) @name) @def.method))

; Functions inside a trait, with or without a body.
(trait_item
  body: (declaration_list
    (function_item name: (identifier) @name) @def.method))

(trait_item
  body: (declaration_list
    (function_signature_item name: (identifier) @name) @def.method))

(struct_item name: (type_identifier) @name) @def.class
(union_item name: (type_identifier) @name) @def.class
(enum_item name: (type_identifier) @name) @def.enum
(trait_item name: (type_identifier) @name) @def.interface
(type_item name: (type_identifier) @name) @def.type

; ---- references ----

; open()
(call_expression function: (identifier) @name) @ref.call
(call_expression
  function: (generic_function function: (identifier) @name)) @ref.call

; Store::open() and store::open()
(call_expression
  function: (scoped_identifier
    path: (_) @receiver
    name: (identifier) @name)) @ref.call
(call_expression
  function: (generic_function
    function: (scoped_identifier
      path: (_) @receiver
      name: (identifier) @name))) @ref.call

; store.save()
(call_expression
  function: (field_expression
    value: (_) @receiver
    field: (field_identifier) @name)) @ref.call
(call_expression
  function: (generic_function
    function: (field_expression
      value: (_) @receiver
      field: (field_identifier) @name))) @ref.call

; Store { path }
(struct_expression name: (type_identifier) @name) @ref.new
(struct_expression
  name: (scoped_type_identifier
    path: (_) @receiver
    name: (type_identifier) @name)) @ref.new

; impl Save for Store
(impl_item trait: (type_identifier) @name type: (_) @owner) @ref.implements

; impl From<Path> for Store
(impl_item
  trait: (generic_type type: (type_identifier) @name)
  type: (_) @owner) @ref.implements

; impl fmt::Display for Store
(impl_item
  trait: (scoped_type_identifier path: (_) @receiver name: (type_identifier) @name)
  type: (_) @owner) @ref.implements

; ---- variables whose type the code states ----

; let s: Store = ...
(let_declaration pattern: (identifier) @name type: (_) @type) @bind

; let s = Store::open(...)
(let_declaration !type pattern: (identifier) @name value: (_) @type) @bind

; fn f(s: &Store)
(parameter pattern: (identifier) @name type: (_) @type) @bind

; struct Shop { store: Store }
(field_declaration name: (field_identifier) @name type: (_) @type) @bind.field

; ---- imports ----

(use_declaration) @import.stmt

; `mod store;` says that the file `store.rs` is part of this module.
(mod_item !body) @import.stmt
