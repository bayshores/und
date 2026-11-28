; What we pick out of a Go file. The capture names (@def.class,
; @ref.call, ...) are explained in `src/extract/mod.rs`.

; ---- definitions ----

(function_declaration name: (identifier) @name) @def.function

; func (s *Store) Save() { ... }
(method_declaration name: (field_identifier) @name) @def.method

(type_spec name: (type_identifier) @name type: (struct_type)) @def.class
(type_spec name: (type_identifier) @name type: (interface_type)) @def.interface
(type_spec name: (type_identifier) @name) @def.type
(type_alias name: (type_identifier) @name) @def.type

; The methods an interface asks for.
(interface_type (method_elem name: (field_identifier) @name) @def.method)

; ---- references ----

; open()
(call_expression function: (identifier) @name) @ref.call

; store.Open() and s.Save()
(call_expression
  function: (selector_expression
    operand: (_) @receiver
    field: (field_identifier) @name)) @ref.call

; Store{...}
(composite_literal type: (type_identifier) @name) @ref.new

; store.Store{...}
(composite_literal
  type: (qualified_type
    package: (package_identifier) @receiver
    name: (type_identifier) @name)) @ref.new

; A struct that embeds another struct gets its methods, like "extends".
(struct_type
  (field_declaration_list
    (field_declaration !name type: (type_identifier) @name) @ref.extends))

; ---- variables whose type the code states ----

; func f(s *Store), and the receiver in func (s *Store) Save()
(parameter_declaration name: (identifier) @name type: (_) @type) @bind

; var s Store
(var_spec name: (identifier) @name type: (_) @type) @bind

; var s = Store{}
(var_spec !type name: (identifier) @name value: (expression_list . (_) @type .)) @bind

; s := NewStore()
(short_var_declaration
  left: (expression_list . (identifier) @name .)
  right: (expression_list . (_) @type .)) @bind

; s, err := NewStore()
(short_var_declaration
  left: (expression_list . (identifier) @name (identifier) .)
  right: (expression_list . (_) @type .)) @bind

; type Shop struct { store *Store }
(field_declaration name: (field_identifier) @name type: (_) @type) @bind.field

; ---- imports and the package name ----

(import_spec) @import.stmt
(package_clause) @import.stmt
