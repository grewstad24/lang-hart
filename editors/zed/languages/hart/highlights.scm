; Visibility & Mutability Modifiers
[
  "pub"
  "mut"
] @keyword.modifier

; Module & Import Keywords
[
  "mod"
  "use"
] @keyword.import

; Declaration Keywords
"fun" @keyword.function
(function_type
  "fun" @type)
"from" @keyword.function
"type" @keyword.type
"const" @keyword.storage

; Control Flow Keywords
[
  "if"
  "else"
  "match"
] @keyword.conditional

[
  "repeat"
  "for"
  "while"
  "until"
  "in"
  "using"
] @keyword.repeat

[
  "return"
  "yield"
  "break"
  "continue"
  "defer"
] @keyword.return

"as" @keyword.operator
"or" @keyword.operator

; Types
(primitive_type) @type.builtin
(type_identifier) @type
(qualified_type_identifier
  namespace: (identifier) @module
  name: (type_identifier) @type)

; Variables & Identifiers (default fallback first)
(identifier) @variable

(qualified_identifier
  namespace: (identifier) @module
  name: (identifier) @variable)

(mut_declaration
  name: (identifier) @variable)

(const_declaration
  name: (identifier) @constant)

; Parameters & Loop/Match Binders
(parameter
  name: (identifier) @variable.parameter)

(match_expression
  binder: (identifier) @variable.parameter)

(repeat_expression
  binder: (identifier) @variable.parameter)

(while_expression
  binder: (identifier) @variable.parameter)

(until_expression
  binder: (identifier) @variable.parameter)

(for_expression
  binder: (identifier) @variable.parameter)

; Fields & Properties
(struct_field_type
  name: (identifier) @property)

(struct_field_init
  name: (identifier) @property)

(field_expression
  field: (identifier) @property)

; Functions (definitions, calls, method-style UFCS calls)
(function_identifier) @function

(function_declaration
  name: (identifier) @function.definition)

(call_expression
  function: (field_expression
    field: (identifier) @function.method))

(call_expression
  function: (function_identifier) @function.call)

(call_expression
  function: (qualified_identifier
    namespace: (identifier) @module
    name: (identifier) @function.call))

; Intrinsics & Builtins
"SizeOf!" @function.macro
"AsTypeOf!" @function.macro
"TypeInfo!" @function.macro
(src_expression) @function.macro
(captured_identifier) @variable.builtin

; Literals
(integer_literal) @number
(string_literal) @string
(escape_sequence) @string.escape

; Comments
(comment) @comment

; Operators
[
  "="
  "=="
  "+="
  "-="
  "*="
  "/="
  ":"
  "=>"
  "."
  "*"
  "&"
  "&mut"
  "+"
  "-"
  "/"
  "%"
  "="
  "!="
  "<"
  "<="
  ">"
  ">="
] @operator

; Punctuation
[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

[
  ","
  ";"
  "::"
  "::*"
] @punctuation.delimiter

(variadic_parameter) @punctuation.delimiter

; Modules & Namespaces
(mod_declaration name: (module_path) @module)
(use_directive path: (module_path) @module)
(use_directive alias: (identifier) @module)

(symbol_literal) @string.special.symbol
(symbol_literal
  ":" @string.special.symbol
  (identifier) @string.special.symbol)

(symbol_type) @type
(symbol_type
  ":" @type
  (identifier) @type)
