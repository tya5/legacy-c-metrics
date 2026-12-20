# Internal AST evidence fixture (issue #16)

`main.c` and `ops.h` are synthetic and run inside `/project` with an explicit
C/gnu17 `x86_64-unknown-linux-gnu` profile. The same AST parse drives PPCallbacks.
The table uses 1-based physical byte columns, unaffected by `#line`.

| Point | Enabled | Spelling | Expansion | Origin | Activation |
|---|---|---|---|---|---|
| `demo` name (base) | both | main [2,6] | main [2,6] | source file | unconditional |
| direct `if` | both | main [3,3] | main [3,3] | source file | unconditional |
| `BODY` `if` | 1 | ops [1,17] | main [5,3] | replacement | selected arm |
| `PASS` argument `if` | 1 | main [6,8] | main [6,3] | source file | selected arm |
| else-arm `while` | 0 | main [8,3] | main [8,3] | source file | selected arm |

That gives four and three internal points, respectively. The `PASS` point
still has an argument expansion frame. Neither number is a public metric.
Other bridge cases lock down relayed origins and two AST points sharing one
physical spelling; a macro-defined function and its name-based base point;
all LCM-BC-v1 kinds (including `?:` with a shared expression visited once);
and `condition_unknown` for a point physically in an included file rather
than at a proven main-file activation site. Scratch-buffer spelling from
`CAT(i,f)` is generated; an empty paste operand in `CAT(if,)` retains the
spelling of the real argument. A virtual file's presumed `<scratch space>`
name does not turn its physical spelling into a generated token.

A valid empty TU is complete. Syntax and semantic errors discard AST evidence
but keep the PP events and PP complete status. A missing header or `#error`
keeps the observed PP prefix and has PP and AST both partial. In all cases the
base source-only hash and measurements are independent of AST evidence.

Written runtime VLA bounds in function-body declarations are evaluated once:
`int (*p)[x && bump() ? 1 : 2]`, the direct array with the same bound, and a
local `typedef` for the array each yield base + `&&` + `?`; subsequent uses of
that typedef add nothing. A fixed-size array adds only the base point of its
function. This traversal does not add arbitrary type subtrees, casts,
`sizeof` type operands, or parameter declarators.

Mixed dimensions such as `[1 ? 2 : 3][n]` can have a Clang variable-array
node for the fixed outer dimension. Both pointer and direct declarations
contribute no decision point from that constant dimension. Replacing the
inner dimension with `[n ? 4 : 5]` contributes its dynamic `?` only. The
same constant ternary in an ordinary initializer is still an AST point:
the integer-constant-expression filter applies to array bounds only.
