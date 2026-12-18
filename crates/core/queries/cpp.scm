; Tree-sitter query for C++.

; ---- definitions ----------------------------------------------------------

(class_specifier
  name: (type_identifier) @name
  body: (field_declaration_list)) @def.class

(struct_specifier
  name: (type_identifier) @name
  body: (field_declaration_list)) @def.class

(enum_specifier
  name: (type_identifier) @name
  body: (enumerator_list)) @def.enum

(namespace_definition
  name: (namespace_identifier) @name) @def.class

(alias_declaration name: (type_identifier) @name) @def.type
(type_definition declarator: (type_identifier) @name) @def.type

(function_definition
  declarator: (function_declarator
    declarator: (identifier) @name)) @def.function

(function_definition
  declarator: (pointer_declarator
    declarator: (function_declarator
      declarator: (identifier) @name))) @def.function

(function_definition
  declarator: (reference_declarator
    (function_declarator
      declarator: (identifier) @name))) @def.function

; Inline class methods
(function_definition
  declarator: (function_declarator
    declarator: (field_identifier) @name)) @def.method

(function_definition
  declarator: (pointer_declarator
    declarator: (function_declarator
      declarator: (field_identifier) @name))) @def.method

; Out-of-line methods: void Foo::bar() {}
(function_definition
  declarator: (function_declarator
    declarator: (qualified_identifier
      name: (identifier) @name))) @def.method

(function_definition
  declarator: (pointer_declarator
    declarator: (function_declarator
      declarator: (qualified_identifier
        name: (identifier) @name)))) @def.method

; Method declarations inside class/struct headers
(field_declaration
  declarator: (function_declarator
    declarator: (field_identifier) @name)) @def.method

; Free function declarations in headers (top-level only)
(declaration
  declarator: (function_declarator
    declarator: (identifier) @name)) @def.function.toplevel

; ---- references -----------------------------------------------------------

(call_expression function: (identifier) @name) @ref.call

(call_expression
  function: (field_expression
    argument: (_) @receiver
    field: (field_identifier) @name)) @ref.call

(call_expression
  function: (qualified_identifier
    scope: (_) @receiver
    name: (identifier) @name)) @ref.call

(new_expression type: (type_identifier) @name) @ref.new

(base_class_clause (type_identifier) @name) @ref.extends

; ---- includes -------------------------------------------------------------

(preproc_include) @import.stmt
