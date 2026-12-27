#ifndef LCM_EFFECTIVE_AST_EXITS_H
#define LCM_EFFECTIVE_AST_EXITS_H

#include <cstdint>

namespace clang {
class ASTContext;
class FunctionDecl;
} // namespace clang

namespace lcm {

// ADR-061 EXIT_POINT_COUNT of a function definition in the expanded AST: its
// return statements, plus its calls to functions that do not return (outside
// unevaluated operands), plus 1 when control can fall off the end of the body
// (Clang's CFG with the default options).
int64_t exitPoints(clang::ASTContext &ctx, const clang::FunctionDecl &fn);

} // namespace lcm
#endif
