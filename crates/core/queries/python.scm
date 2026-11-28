; What we pick out of a Python file. The capture names (@def.class,
; @ref.call, ...) are explained in `src/extract/mod.rs`.

; ---- definitions ----

(class_definition name: (identifier) @name) @def.class

; A function written directly inside a class is a method.
(class_definition
  body: (block
    (function_definition name: (identifier) @name) @def.method))

(class_definition
  body: (block
    (decorated_definition
      definition: (function_definition name: (identifier) @name) @def.method)))

(function_definition name: (identifier) @name) @def.function

; ---- references ----

; foo()
(call function: (identifier) @name) @ref.call

; thing.foo()
(call
  function: (attribute
    object: (_) @receiver
    attribute: (identifier) @name)) @ref.call

; class Circle(Shape)
(class_definition
  superclasses: (argument_list (identifier) @name @ref.extends))

; class Circle(shapes.Shape)
(class_definition
  superclasses: (argument_list
    (attribute
      object: (_) @receiver
      attribute: (identifier) @name) @ref.extends))

; ---- variables whose type the code states ----

; cart: Cart = ...
(assignment
  left: (identifier) @name
  type: (type (identifier) @type)) @bind

; cart = Cart()
(assignment
  left: (identifier) @name
  right: (call function: (identifier) @type)) @bind

; def pay(cart: Cart)
(typed_parameter
  (identifier) @name
  type: (type (identifier) @type)) @bind

; def pay(cart: Cart = None)
(typed_default_parameter
  name: (identifier) @name
  type: (type (identifier) @type)) @bind

; self.cart: Cart = ...
(assignment
  left: (attribute
    object: (identifier) @_self
    attribute: (identifier) @name)
  type: (type (identifier) @type)
  (#eq? @_self "self")) @bind.field

; self.cart = Cart()
(assignment
  left: (attribute
    object: (identifier) @_self
    attribute: (identifier) @name)
  right: (call function: (identifier) @type)
  (#eq? @_self "self")) @bind.field

; ---- imports ----

(import_statement) @import.stmt
(import_from_statement) @import.stmt
