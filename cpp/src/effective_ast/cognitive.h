#ifndef LCM_EFFECTIVE_AST_COGNITIVE_H
#define LCM_EFFECTIVE_AST_COGNITIVE_H

#include <cstdint>

namespace clang {
class FunctionDecl;
}

namespace lcm {

// ADR-039 LCM-COG-v1: the cognitive complexity of the function body in the
// expanded AST. `if`, `for`, `while`, `do` and `switch` are 1 + the number of
// control bodies around them (an `else if` has the depth of its chain's first
// `if`), a plain `else` is 1, and the `&&`/`||` of one complete expression
// are 1 for the first and 1 for every change of operator, in the order of the
// expression tree.
int64_t cognitiveComplexity(const clang::FunctionDecl &fn);

} // namespace lcm
#endif
