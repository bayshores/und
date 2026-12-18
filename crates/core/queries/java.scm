; Tree-sitter query for Java.

; ---- definitions ----------------------------------------------------------

(class_declaration name: (identifier) @name) @def.class
(record_declaration name: (identifier) @name) @def.class
(interface_declaration name: (identifier) @name) @def.interface
(enum_declaration name: (identifier) @name) @def.enum
(method_declaration name: (identifier) @name) @def.method
(constructor_declaration name: (identifier) @name) @def.method

; ---- references -----------------------------------------------------------

(method_invocation !object name: (identifier) @name) @ref.call
(method_invocation
  object: (_) @receiver
  name: (identifier) @name) @ref.call

(object_creation_expression type: (type_identifier) @name) @ref.new
(object_creation_expression
  type: (generic_type (type_identifier) @name)) @ref.new

(superclass (type_identifier) @name) @ref.extends
(superclass (generic_type (type_identifier) @name)) @ref.extends
(super_interfaces (type_list (type_identifier) @name)) @ref.implements
(super_interfaces (type_list (generic_type (type_identifier) @name))) @ref.implements
(extends_interfaces (type_list (type_identifier) @name)) @ref.extends
(extends_interfaces (type_list (generic_type (type_identifier) @name))) @ref.extends

; ---- variables with a known type ------------------------------------------

(formal_parameter
  type: (type_identifier) @type
  name: (identifier) @name) @bind

(local_variable_declaration
  type: (type_identifier) @type
  declarator: (variable_declarator name: (identifier) @name)) @bind

(field_declaration
  type: (type_identifier) @type
  declarator: (variable_declarator name: (identifier) @name)) @bind.field

; ---- imports and package --------------------------------------------------

(import_declaration) @import.stmt
(package_declaration) @import.stmt
