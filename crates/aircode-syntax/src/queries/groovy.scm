[(line_comment) (block_comment)] @comment
[(string_literal) (character_literal)] @string
[(decimal_integer_literal) (decimal_floating_point_literal) (hex_integer_literal)] @number
(type_identifier) @type
(class_declaration (identifier) @type)
(method_declaration (identifier) @function)
["class" "public" "private" "abstract" "extends" "def" "return" "new" "final" "static" "import" "package" "interface" "if" "else" "throw" "try" "catch" "finally" "for" "in" "while" "switch" "case" "break"] @keyword
