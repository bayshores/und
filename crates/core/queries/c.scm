; Tree-sitter query for C.

; ---- definitions ----------------------------------------------------------

(function_definition
  declarator: (function_declarator
    declarator: (identifier) @name)) @def.function

(function_definition
  declarator: (pointer_declarator
    declarator: (function_declarator
      declarator: (identifier) @name))) @def.function

(function_definition
  declarator: (pointer_declarator
    declarator: (pointer_declarator
      declarator: (function_declarator
        declarator: (identifier) @name)))) @def.function

; Header prototypes (top-level only)
(declaration
  declarator: (function_declarator
    declarator: (identifier) @name)) @def.function.toplevel

(declaration
  declarator: (pointer_declarator
    declarator: (function_declarator
      declarator: (identifier) @name))) @def.function.toplevel

(struct_specifier
  name: (type_identifier) @name
  body: (field_declaration_list)) @def.class

(union_specifier
  name: (type_identifier) @name
  body: (field_declaration_list)) @def.class

(enum_specifier
  name: (type_identifier) @name
  body: (enumerator_list)) @def.enum

(type_definition
  declarator: (type_identifier) @name) @def.type

; ---- references -----------------------------------------------------------

(call_expression function: (identifier) @name) @ref.call

(call_expression
  function: (field_expression
    argument: (_) @receiver
    field: (field_identifier) @name)) @ref.call

; ---- includes -------------------------------------------------------------

(preproc_include) @import.stmt
