; Tree-sitter query for Kotlin.

; ---- definitions ----------------------------------------------------------

(class_declaration name: (identifier) @name) @def.class
(object_declaration name: (identifier) @name) @def.class
(type_alias type: (identifier) @name) @def.type

(function_declaration name: (identifier) @name) @def.function
(class_body (function_declaration name: (identifier) @name) @def.method)

; ---- references -----------------------------------------------------------

(call_expression (identifier) @name) @ref.call

(call_expression
  (navigation_expression
    (_) @receiver
    (identifier) @name)) @ref.call

(delegation_specifier
  (constructor_invocation
    (user_type (identifier) @name))) @ref.extends

(delegation_specifier
  (user_type (identifier) @name)) @ref.extends

; ---- imports and package --------------------------------------------------

(import) @import.stmt
(package_header) @import.stmt
