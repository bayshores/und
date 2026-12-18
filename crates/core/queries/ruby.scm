; Tree-sitter query for Ruby.

; ---- definitions ----------------------------------------------------------

(class name: (constant) @name) @def.class
(class name: (scope_resolution name: (constant) @name)) @def.class
(module name: (constant) @name) @def.class
(module name: (scope_resolution name: (constant) @name)) @def.class

(method name: (identifier) @name) @def.function
(class (body_statement (method name: (identifier) @name) @def.method))
(module (body_statement (method name: (identifier) @name) @def.method))
(singleton_method name: (identifier) @name) @def.method

; ---- references -----------------------------------------------------------

(call !receiver method: (identifier) @name) @ref.call
(call receiver: (_) @receiver method: (identifier) @name) @ref.call

(superclass (constant) @name) @ref.extends
(superclass (scope_resolution name: (constant) @name)) @ref.extends

; ---- requires -------------------------------------------------------------

(call
  !receiver
  method: (identifier) @_fn
  (#match? @_fn "^(require|require_relative|load)$")) @import.require
