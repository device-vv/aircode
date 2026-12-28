[(line_comment) (block_comment)] @comment
[(string_literal) (multiline_string_literal) (character_literal)] @string
[(number_literal) (float_literal)] @number
(user_type (identifier) @type)
(class_declaration (identifier) @type)
(function_declaration (identifier) @function)
(call_expression (identifier) @function)
["fun" "class" "data" "object" "val" "var" "return" "if" "when" "else" "for" "in" "while" "do" "is" "as" "try" "throw" "catch" "finally" "suspend" "enum" "interface" "private" "public" "override" "package" "import" "internal" "sealed" "abstract" "open" "companion" "lateinit" "this" "super" "inline" "const"] @keyword
