[(line_comment) (block_comment)] @comment
[(integer_literal) (float_literal)] @number
[(character_literal) (string_literal) (command_literal)] @string
(call_expression (identifier) @function)
(macro_identifier) @macro
["begin" "function" "end" "struct" "mutable" "using" "import" "module" "macro" "export" "try" "catch" "finally" "return" "const" "if" "else" "elseif" "while" "for" "let" "local" "global" "type" "abstract" "do" "where"] @keyword
