module.exports = grammar({
  name: 'arca',

  extras: $ => [/\s/, $.comment],

  rules: {
    source_file: $ => repeat($._declaration),

    comment: $ => token(choice(
      seq('//', /.*/),
      seq('/*', /[^*]*\*+([^/*][^*]*\*+)*/, '/')
    )),

    _declaration: $ => choice(
      $.function_declaration,
      $.struct_declaration,
      $.interface_declaration,
      $.extend_declaration,
      $.extern_declaration
    ),

    function_declaration: $ => seq(
      'fn',
      field('name', $.identifier),
      $.parameter_list,
      optional(seq('->', $.type)),
      $.block
    ),

    struct_declaration: $ => seq(
      'struct',
      field('name', $.identifier),
      optional(seq('implements', $.identifier)),
      $.struct_body
    ),

    interface_declaration: $ => seq(
      'interface',
      field('name', $.identifier),
      '{',
      repeat($.function_signature),
      '}'
    ),

    extend_declaration: $ => seq(
      'extend',
      field('target', $.identifier),
      '{',
      repeat($.function_declaration),
      '}'
    ),

    extern_declaration: $ => seq(
      'extern', 'fn',
      field('name', $.identifier),
      $.parameter_list,
      optional(seq('->', $.type))
    ),

    function_signature: $ => seq(
      'fn',
      field('name', $.identifier),
      $.parameter_list,
      optional(seq('->', $.type))
    ),

    parameter_list: $ => seq('(', optional(sepBy(',', $.parameter)), ')'),
    parameter: $ => choice('self', seq($.identifier, ':', $.type)),
    struct_body: $ => seq('{', repeat(seq($.identifier, ':', $.type)), '}'),

    type: $ => choice(
      $.identifier,
      seq($.identifier, '!', $.identifier),
      seq('dyn', $.identifier)
    ),

    block: $ => seq('{', repeat($._statement), '}'),
    _statement: $ => choice(
      seq('let', optional('mut'), $.identifier, '=', $.expression, optional(';')),
      seq('return', optional($.expression), optional(';')),
      seq($.expression, optional(';'))
    ),

    expression: $ => choice($.identifier, $.number, $.string),
    identifier: $ => /[a-zA-Z_][a-zA-Z0-9_]*/,
    number: $ => /\d+(\.\d+)?/,
    string: $ => /"([^"\\]|\\.)*"/
  }
});

function sepBy(sep, rule) {
  return seq(rule, repeat(seq(sep, rule)));
}
