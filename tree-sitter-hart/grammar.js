const PREC = {
  ASSIGN: 1,
  UNION: 2,
  COMPARE: 3,
  ADD: 4,
  MULTIPLY: 5,
  UNARY: 6,
  CAST: 7,
  POSTFIX: 8,
  CALL: 9,
  PRIMARY: 10,
};

module.exports = grammar({
  name: 'hart',

  extras: $ => [
    /[ \t\r]/,
    $.comment,
  ],

  conflicts: $ => [
    [$.type_identifier, $.identifier],
    [$.struct_field_type, $._non_assignment_expression],
    [$.symbol_literal, $.symbol_type],
    [$.tuple_type, $.argument_list],
    [$.call_override, $._non_assignment_expression],
    [$.struct_type, $.block],
  ],

  rules: {
    source_file: $ => repeat(choice($._item, $._nl)),

    _nl: $ => /\n/,

    _item: $ => choice(
      $.mod_declaration,
      $.pub_block,
      $.use_directive,
      $.type_definition,
      $.const_declaration,
      $.function_declaration,
    ),

    pub_block: $ => seq(
      'pub',
      '{',
      repeat(choice(seq(choice($.use_directive, $.identifier), optional(',')), $._nl)),
      '}'
    ),

    function_declaration: $ => seq(
      'fun',
      field('name', $.identifier),
      optional($.type_parameter_list),
      field('parameters', $.parameter_list),
      field('return_type', $._type),
      choice(
        seq('from', field('link_name', $.string_literal)),
        field('body', $.block)
      )
    ),

    type_parameter_list: $ => seq(
      '[',
      commaSep($.identifier),
      ']'
    ),

    const_declaration: $ => prec.right(PREC.ASSIGN, seq(
      'const',
      field('name', $.identifier),
      optional(field('type', $._type)),
      field('value', $._expression)
    )),

    comment: $ => token(seq('#', /[^#\r\n]*/, optional('#'))),

    // Modules & Use
    module_path: $ => seq($.identifier, repeat(seq('::', $.identifier))),

    mod_declaration: $ => seq(
      'mod',
      field('name', $.module_path)
    ),

    use_directive: $ => seq(
      'use',
      field('path', $.module_path),
      optional(choice(
        '::*',
        seq('as', field('alias', $.identifier)),
      )),
    ),

    // Type Definitions
    type_definition: $ => seq(
      'type',
      field('name', $.type_identifier),
      optional($.type_parameter_list),
      repeat($._nl),
      field('type', $._type)
    ),

    // Functions
    parameter_list: $ => seq(
      '(',
      commaSep(choice($.parameter, $.captured_parameter, $.variadic_parameter)),
      ')'
    ),

    captured_parameter: $ => seq(
      field('name', $.captured_identifier),
      field('type', $._type)
    ),

    parameter: $ => seq(
      field('name', $.identifier),
      field('type', $._type)
    ),

    variadic_parameter: $ => '...',

    // Types
    _type: $ => choice(
      $.primitive_type,
      $.qualified_type_identifier,
      $.generic_type,
      $.type_identifier,
      $.pointer_type,
      $.array_type,
      $.struct_type,
      $.tuple_type,
      $.union_type,
      $.function_type,
      $.symbol_type,
      $.inferred_type,
      $.parenthesized_type,
    ),

    inferred_type: $ => '_',

    function_type: $ => prec.right(seq(
      'fun',
      '(',
      commaSep(choice(
        $.captured_parameter,
        seq(optional($.identifier), $._type),
        $.variadic_parameter
      )),
      ')',
      optional(field('return_type', $._type))
    )),

    generic_type: $ => prec(PREC.PRIMARY, seq(
      choice($.type_identifier, $.qualified_type_identifier),
      '[',
      commaSep($._type),
      ']'
    )),

    qualified_type_identifier: $ => prec(PREC.PRIMARY, seq(
      repeat1(seq(field('namespace', $.identifier), '::')),
      field('name', $.type_identifier)
    )),

    primitive_type: $ => choice(
      's16', 's32', 's64',
      'u8', 'u16', 'u32', 'u64',
      'usize', 'ssize',
      'opaque', 'never'
    ),

    type_identifier: $ => token(/[a-zA-Z_][a-zA-Z0-9_]*/),

    pointer_type: $ => prec(PREC.POSTFIX, seq(
      $._type,
      choice(seq('.', '&mut'), seq('.', '&'))
    )),

    array_type: $ => prec(PREC.UNARY, seq(
      '[',
      field('size', $.integer_literal),
      ']',
      field('element', $._type)
    )),

    struct_type: $ => seq(
      '{',
      repeat(choice(seq($.struct_field_type, optional(',')), $._nl)),
      '}'
    ),

    tuple_type: $ => choice(
      seq('(', ')'),
      seq(
        '(',
        $._type,
        ',',
        commaSep($._type),
        ')'
      )
    ),

    struct_field_type: $ => seq(
      field('name', $.identifier),
      field('type', $._type)
    ),

    union_type: $ => prec.left(PREC.UNION, seq(
      field('left', $._type),
      choice('or', token(seq(repeat1(seq(/\n/, /[ \t\r]*/)), 'or', /[ \t\r\n]/))),
      repeat($._nl),
      field('right', $._type)
    )),

    parenthesized_type: $ => seq('(', $._type, ')'),

    // Block
    block: $ => prec(PREC.PRIMARY - 1, seq(
      '{',
      repeat(choice($._expression, $._nl)),
      '}'
    )),

    // Expressions
    _expression: $ => choice(
      $._non_assignment_expression,
      $.assignment_expression,
    ),

    _non_assignment_expression: $ => choice(
      $.const_declaration,
      $.mut_declaration,
      $.binary_expression,
      $.cast_expression,
      $.call_expression,
      $.method_call_expression,
      $.field_expression,
      $.dereference_expression,
      $.address_of_expression,
      $.index_expression,
      $.if_expression,
      $.match_expression,
      $.repeat_expression,
      $.while_expression,
      $.until_expression,
      $.for_expression,
      $.defer_expression,
      $.return_expression,
      $.yield_expression,
      $.break_expression,
      $.continue_expression,
      $.spread_expression,
      $.sizeof_expression,
      $.typeinfo_expression,
      $.astypeof_expression,
      $.captured_identifier,
      $.src_expression,
      $.parenthesized_expression,
      $.struct_literal,
      $.tuple_literal,
      $.array_literal,
      $.block,
      $._literal,
      $.qualified_identifier,
      $.identifier,
    ),

    qualified_identifier: $ => prec(PREC.PRIMARY, seq(
      repeat1(seq(field('namespace', $.identifier), '::')),
      field('name', $.identifier)
    )),

    mut_declaration: $ => prec.right(PREC.ASSIGN, seq(
      'mut',
      field('name', choice($.identifier, $.captured_identifier)),
      optional(seq('=', field('value', $._expression)))
    )),

    assignment_expression: $ => prec.right(PREC.ASSIGN, seq(
      field('left', choice($.identifier, $.captured_identifier, $.dereference_expression, $.field_expression, $.index_expression)),
      field('operator', choice('=', '+=', '-=', '*=', '/=')),
      field('right', $._expression)
    )),

    binary_expression: $ => {
      const table = [
        [PREC.COMPARE, choice('==', '!=', '<', '<=', '>', '>=')],
        [PREC.ADD, choice('+', '-')],
        [PREC.MULTIPLY, choice('*', '/', '%')],
      ];

      return choice(...table.map(([precedence, operator]) =>
        prec.left(precedence, seq(
          field('left', $._expression),
          field('operator', operator),
          field('right', $._expression)
        ))
      ));
    },

    cast_expression: $ => prec.left(PREC.CAST, seq(
      field('expression', $._expression),
      'as',
      field('type', $._type)
    )),

    field_expression: $ => prec.left(PREC.POSTFIX, seq(
      field('expression', $._expression),
      '.',
      field('field', choice($.identifier, $.integer_literal, 'SizeOf!', 'AsTypeOf!', 'TypeInfo!'))
    )),

    dereference_expression: $ => prec.left(PREC.POSTFIX, seq(
      field('expression', $._expression),
      '.',
      '*'
    )),

    address_of_expression: $ => prec.left(PREC.POSTFIX, seq(
      field('expression', $._expression),
      choice(seq('.', '&mut'), seq('.', '&'))
    )),

    index_expression: $ => prec.left(PREC.POSTFIX, seq(
      field('expression', $._expression),
      '[',
      field('index', $._expression),
      ']'
    )),

    call_expression: $ => choice(
      prec.left(PREC.CALL, seq(
        field('function', choice(
          prec(1, alias($.identifier, $.function_identifier)),
          prec(1, $.qualified_identifier),
          $._expression
        )),
        field('arguments', $.argument_list)
      )),
      prec.left(PREC.POSTFIX, seq(
        field('function', $._expression),
        $.type_arguments,
        field('arguments', $.argument_list)
      ))
    ),

    method_call_expression: $ => prec.left(PREC.POSTFIX, seq(
      field('receiver', $._expression),
      '.',
      field('method', alias(choice($.identifier, 'SizeOf!', 'AsTypeOf!', 'TypeInfo!'), $.function_identifier)),
      optional($.type_arguments),
      field('arguments', $.argument_list)
    )),

    type_arguments: $ => seq(
      '[',
      commaSep1($._type),
      ']'
    ),

    argument_list: $ => seq(
      '(',
      commaSep(choice($.call_override, $._expression)),
      ')'
    ),

    call_override: $ => seq(
      field('name', $.captured_identifier),
      field('value', $._expression)
    ),

    if_expression: $ => seq(
      'if',
      '{',
      repeat(choice($.if_arm, $._nl)),
      '}'
    ),

    if_arm: $ => prec.right(seq(
      field('condition', choice($._expression, 'else')),
      '=>',
      repeat($._nl),
      field('body', $._expression),
      optional(choice(',', ';', repeat1($._nl)))
    )),

    match_expression: $ => seq(
      'match',
      field('value', $._expression),
      optional(seq(
        'using',
        field('binder', $.identifier)
      )),
      '{',
      repeat(choice($.match_arm, $._nl)),
      '}'
    ),

    match_arm: $ => prec.right(seq(
      field('pattern', choice($._type, 'else')),
      '=>',
      repeat($._nl),
      field('body', $._expression),
      optional(choice(',', ';', repeat1($._nl)))
    )),

    repeat_expression: $ => prec.right(seq(
      'repeat',
      field('count', $._expression),
      optional(seq('using', field('binder', $.identifier))),
      field('body', $.block),
    )),

    while_expression: $ => prec.right(seq(
      'while',
      field('condition', $._expression),
      optional(seq('using', field('binder', $.identifier))),
      field('body', $.block),
    )),

    until_expression: $ => prec.right(seq(
      'until',
      field('condition', $._expression),
      optional(seq('using', field('binder', $.identifier))),
      field('body', $.block),
    )),

    for_expression: $ => prec.right(seq(
      'for',
      choice(
        seq(field('binder', $.identifier), 'in', field('iterable', $._expression)),
        field('iterable', $._expression),
      ),
      field('body', $.block),
    )),

    defer_expression: $ => prec.right(seq(
      'defer',
      field('value', $._expression)
    )),

    return_expression: $ => prec.right(seq(
      'return',
      optional($._expression)
    )),

    yield_expression: $ => prec.right(seq(
      'yield',
      optional($._expression)
    )),

    break_expression: $ => seq('break'),

    continue_expression: $ => seq('continue'),

    spread_expression: $ => prec(PREC.UNARY, seq(
      '...',
      field('value', $._expression)
    )),

    typeinfo_expression: $ => prec(PREC.PRIMARY, seq(
      'TypeInfo!',
      '[',
      field('type', $._type),
      ']',
      '(',
      ')'
    )),

    sizeof_expression: $ => prec(PREC.PRIMARY, seq(
      'SizeOf!',
      field('value', $._expression)
    )),

    astypeof_expression: $ => prec(PREC.PRIMARY, seq(
      'AsTypeOf!',
      '(',
      field('expression', $._expression),
      ',',
      field('target', $._expression),
      ')'
    )),

    captured_identifier: $ => token(seq('@', /[a-z_][a-z0-9_]*/)),

    src_expression: $ => prec(PREC.PRIMARY, seq('Src!', '(', ')')),

    parenthesized_expression: $ => prec(PREC.PRIMARY, seq(
      '(',
      $._non_assignment_expression,
      ')'
    )),

    struct_literal: $ => prec(PREC.PRIMARY, seq(
      '.',
      '{',
      repeat1(choice(seq($.struct_field_init, optional(',')), $._nl)),
      '}'
    )),

    tuple_literal: $ => prec(PREC.PRIMARY, seq(
      '.',
      '(',
      commaSep($._expression),
      ')'
    )),

    struct_field_init: $ => choice(
      prec(PREC.ASSIGN + 1, seq(
        field('name', $.identifier),
        field('value', $._expression)
      )),
      $.spread_expression,
    ),

    array_literal: $ => seq(
      '[',
      commaSep($._expression),
      ']'
    ),

    // Literals
    _literal: $ => choice(
      $.integer_literal,
      $.string_literal,
      $.symbol_literal,
    ),

    integer_literal: $ => token(seq(
      optional('-'),
      choice(
        /0x[0-9a-fA-F]+/,
        /[0-9]+/
      )
    )),

    string_literal: $ => seq(
      '"',
      repeat(choice(
        token.immediate(prec(1, /[^"\\\n]+/)),
        $.escape_sequence
      )),
      token.immediate('"')
    ),

    escape_sequence: $ => token.immediate(prec(1, seq('\\', choice(
      /[^xuU]/,
      /\d{2,3}/,
      /x[0-9a-fA-F]{2}/,
      /u[0-9a-fA-F]{4}/,
      /u\{[0-9a-fA-F]+\}/,
      /U[0-9a-fA-F]{8}/
    )))),

    symbol_literal: $ => prec(PREC.PRIMARY, seq(':', $.identifier)),

    symbol_type: $ => prec(PREC.PRIMARY, seq(':', $.identifier)),

    identifier: $ => token(/[a-zA-Z_][a-zA-Z0-9_]*/),
  }
});

function commaSep(rule) {
  return repeat(seq(rule, optional(',')));
}

function commaSep1(rule) {
  return repeat1(seq(rule, optional(',')));
}
