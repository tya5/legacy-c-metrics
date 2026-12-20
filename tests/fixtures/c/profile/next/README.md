# Next-header evidence (#36, LLVM 18.1.8)

Search roots are `first`, then `second`. Main includes `first/same.h`;
its literal ordinary probe resolves to that same file, but its direct next
operator and `#include_next` with macro-expanded operands resolve to
`second/same.h`. A separate macro-wrapped operator records invocation
provenance, not the search start: Clang 18.1.8 clears `CurDirLookup` when
entering a macro token lexer, so this wrapped operator resolves to the first
file instead. A user-defined macro of the same name does not count as builtin
use. A synthesized angle operand has no file-backed spelling in the callback.
The first-only header yields a true ordinary probe and a false next probe.
Those outcomes are asserted by the C fixture; the adapter must not use them
(or callback order) to label individual probe rows. It independently records
builtin expansion entry and filename lookup, with distinct locations.
`MALFORMED_NEXT` enters the builtin without a lookup callback; `MISSING_NEXT`
produces an unresolved next directive callback and a PP error.
