; Tree-sitter query for Swift.

; ---- definitions ----------------------------------------------------------

(class_declaration name: (type_identifier) @name) @def.class
(protocol_declaration name: (type_identifier) @name) @def.interface
(typealias_declaration name: (type_identifier) @name) @def.type

(function_declaration name: (simple_identifier) @name) @def.function
(class_body (function_declaration name: (simple_identifier) @name) @def.method)
(protocol_function_declaration name: (simple_identifier) @name) @def.method
(init_declaration "init" @name) @def.method

; ---- references -----------------------------------------------------------

(call_expression (simple_identifier) @name) @ref.call

(call_expression
  (navigation_expression
    target: (_) @receiver
    suffix: (navigation_suffix
      suffix: (simple_identifier) @name))) @ref.call

(inheritance_specifier
  (user_type (type_identifier) @name)) @ref.extends

; ---- imports --------------------------------------------------------------

(import_declaration) @import.stmt
