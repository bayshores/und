; Tree-sitter query for C#.

; ---- definitions ----------------------------------------------------------

(class_declaration name: (identifier) @name) @def.class
(struct_declaration name: (identifier) @name) @def.class
(record_declaration name: (identifier) @name) @def.class
(interface_declaration name: (identifier) @name) @def.interface
(enum_declaration name: (identifier) @name) @def.enum
(method_declaration name: (identifier) @name) @def.method
(constructor_declaration name: (identifier) @name) @def.method
(local_function_statement name: (identifier) @name) @def.function

; ---- references -----------------------------------------------------------

(invocation_expression function: (identifier) @name) @ref.call

(invocation_expression
  function: (member_access_expression
    expression: (_) @receiver
    name: (identifier) @name)) @ref.call

(object_creation_expression type: (identifier) @name) @ref.new
(object_creation_expression
  type: (generic_name (identifier) @name)) @ref.new

(base_list (identifier) @name) @ref.extends
(base_list (generic_name (identifier) @name)) @ref.extends

; ---- variables with a known type ------------------------------------------

(parameter
  type: (identifier) @type
  name: (identifier) @name) @bind

; ---- imports and namespace ------------------------------------------------

(using_directive) @import.stmt
(namespace_declaration) @import.stmt
(file_scoped_namespace_declaration) @import.stmt
