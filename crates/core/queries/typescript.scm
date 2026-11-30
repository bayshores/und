; Tree-sitter query for TypeScript and JavaScript.
;
; Each pattern has one "outer" capture that says what was found:
;   @def.<kind>   a definition; the name is in @name
;   @ref.<kind>   a reference; the name is in @name, the object in @receiver
;   @bind         a variable whose type is written in the code; the variable
;                 is in @name and the type in @type (@bind.field for a
;                 class field, which is used as `this.name`)
;   @import.*     an import; the Rust code in extract/typescript.rs reads it
;   @export.stmt  an export statement; also read by the Rust code
;
; A `.toplevel` suffix means: keep this only when it is not inside another
; definition.

; ---- definitions ----------------------------------------------------------

(function_declaration name: (identifier) @name) @def.function
(generator_function_declaration name: (identifier) @name) @def.function

(class_declaration name: (type_identifier) @name) @def.class
(abstract_class_declaration name: (type_identifier) @name) @def.class

(method_definition
  name: [(property_identifier) (private_property_identifier)] @name) @def.method

; class field holding a function:  handle = () => { ... }
(public_field_definition
  name: [(property_identifier) (private_property_identifier)] @name
  value: [(arrow_function) (function_expression)]) @def.method

; a method listed in an interface, or an abstract method
(method_signature name: (property_identifier) @name) @def.method
(abstract_method_signature name: (property_identifier) @name) @def.method

(interface_declaration name: (type_identifier) @name) @def.interface
(type_alias_declaration name: (type_identifier) @name) @def.type
(enum_declaration name: (identifier) @name) @def.enum

; const add = (a, b) => a + b
(variable_declarator
  name: (identifier) @name
  value: [(arrow_function) (function_expression)]) @def.function

; const Button = memo(() => ...)   (only kept at the top level of a file)
(variable_declarator
  name: (identifier) @name
  value: (call_expression
    function: [
      (identifier) @_wrapper
      (member_expression property: (property_identifier) @_wrapper)
    ]
    arguments: (arguments . [(arrow_function) (function_expression)]))
  (#match? @_wrapper "^(memo|forwardRef|observer|lazy|debounce|throttle|cache|useCallback|defineComponent)$")) @def.function.toplevel

; ---- references -----------------------------------------------------------

(call_expression function: (identifier) @name) @ref.call

(call_expression
  function: (member_expression
    object: (_) @receiver
    property: [(property_identifier) (private_property_identifier)] @name)) @ref.call

; tree-sitter-typescript parses `await name<Type>(...)` as a call whose function is an await_expression
(call_expression
  function: (await_expression (identifier) @name)) @ref.call

(call_expression
  function: (await_expression
    (member_expression
      object: (_) @receiver
      property: [(property_identifier) (private_property_identifier)] @name))) @ref.call

(new_expression constructor: (identifier) @name) @ref.new

(extends_clause value: (identifier) @name) @ref.extends
(extends_type_clause type: (type_identifier) @name) @ref.extends
(extends_type_clause type: (generic_type name: (type_identifier) @name)) @ref.extends
(implements_clause (type_identifier) @name) @ref.implements
(implements_clause (generic_type name: (type_identifier) @name)) @ref.implements

; ---- variables with a known type ------------------------------------------

; const cart = new Cart()
(variable_declarator
  name: (identifier) @name
  value: (new_expression constructor: (identifier) @type)) @bind

; const cart: Cart = ...
(variable_declarator
  name: (identifier) @name
  type: (type_annotation (type_identifier) @type)) @bind

; function f(cart: Cart)  and  function f(cart?: Cart)
(required_parameter
  pattern: (identifier) @name
  type: (type_annotation (type_identifier) @type)) @bind
(optional_parameter
  pattern: (identifier) @name
  type: (type_annotation (type_identifier) @type)) @bind

; class fields:  cart: Cart;   cart = new Cart();
(public_field_definition
  name: (property_identifier) @name
  type: (type_annotation (type_identifier) @type)) @bind.field
(public_field_definition
  name: (property_identifier) @name
  value: (new_expression constructor: (identifier) @type)) @bind.field

; constructor(private cart: Cart) also creates the field this.cart
(required_parameter
  (accessibility_modifier)
  pattern: (identifier) @name
  type: (type_annotation (type_identifier) @type)) @bind.field

; ---- imports and exports --------------------------------------------------

(import_statement) @import.stmt

(call_expression
  function: (identifier) @_fn
  arguments: (arguments . (string) .)
  (#eq? @_fn "require")) @import.require

(call_expression
  function: (import)
  arguments: (arguments . (string))) @import.dynamic

(export_statement) @export.stmt
