(comment) @comment
(block (identifier) @keyword)
(attribute (identifier) @property)
[(string_lit) (quoted_template) (heredoc_template)] @string
(numeric_lit) @number
[(bool_lit) (null_lit) "for" "in" "if" "else"] @keyword
(function_call (identifier) @function)
