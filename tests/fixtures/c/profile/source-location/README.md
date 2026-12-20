# Source-location evidence (#37, LLVM 18.1.8)

GNU C17 with test target `x86_64-unknown-linux-gnu`. C static assertions check
every byte of the FILE/FILE_NAME values (including NUL) before and after
`#line`, independently of physical
byte positions. Header, macro expansion and token paste are distinct origins;
the pasted keyword has no file-backed spelling. `sizeof`, an unselected
`_Generic` association and a constant array bound retain typed syntax without
proving runtime evaluation. The `constructor` priority is normalized to an
integer attribute: the watcher sees the keyword, but there is no retained
`SourceLocExpr` for that occurrence. That does not prove a general AST gap or
license matching the other observations by location or count.
