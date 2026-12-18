; Tree-sitter query for PHP.

; ---- definitions ----------------------------------------------------------

(class_declaration name: (name) @name) @def.class
(interface_declaration name: (name) @name) @def.interface
(trait_declaration name: (name) @name) @def.interface
(enum_declaration name: (name) @name) @def.enum
(function_definition name: (name) @name) @def.function
(method_declaration name: (name) @name) @def.method

; ---- references -----------------------------------------------------------

(function_call_expression function: (name) @name) @ref.call
(function_call_expression
  function: (qualified_name (name) @name)) @ref.call

(member_call_expression
  object: (_) @receiver
  name: (name) @name) @ref.call

(nullsafe_member_call_expression
  object: (_) @receiver
  name: (name) @name) @ref.call

(scoped_call_expression
  scope: (_) @receiver
  name: (name) @name) @ref.call

(object_creation_expression (name) @name) @ref.new
(object_creation_expression (qualified_name (name) @name)) @ref.new

(base_clause (name) @name) @ref.extends
(base_clause (qualified_name (name) @name)) @ref.extends
(class_interface_clause (name) @name) @ref.implements
(class_interface_clause (qualified_name (name) @name)) @ref.implements

; ---- imports and namespace ------------------------------------------------

(namespace_definition) @import.stmt
(namespace_use_declaration) @import.stmt
(require_expression) @import.require
(require_once_expression) @import.require
(include_expression) @import.require
(include_once_expression) @import.require
