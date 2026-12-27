#ifndef LCM_EFFECTIVE_AST_EVALUATION_H
#define LCM_EFFECTIVE_AST_EVALUATION_H

#include "clang/Basic/SourceLocation.h"
#include "llvm/ADT/StringRef.h"

#include <string_view>
#include <vector>

namespace clang {
class FunctionDecl;
}

namespace lcm {

struct EvaluatedPoint {
  llvm::StringRef kind;
  clang::SourceLocation
      location; // Keep macro ancestry for origin classification.
};

enum class EvaluationUncertainty {
  OptionalSizeofBound,
  VariablyModifiedCast,
  UnsupportedType,
  UnsupportedExpression,
  UnsupportedDeclaration,
};

struct EvaluationIssue {
  EvaluationUncertainty reason;
  clang::SourceLocation
      location; // Physical outer expansion, not presumed location.
};

struct FunctionEvaluation {
  static constexpr std::string_view formula = "LCM-BC-v1";
  std::vector<EvaluatedPoint> points;
  std::vector<EvaluationIssue> issues;
  // ADR-041 NESTING_DEPTH: the deepest if/switch/while/do/for, counting the
  // control statements around it in the evaluated AST (one directly in the
  // body, an `else if` at the depth of its `if`); 0 without one.
  int64_t nesting = 0;
  // ADR-044, over the evaluated expressions: STATE_MUTATION_COUNT (`=`,
  // compound assignments, prefix and postfix `++`/`--`),
  // POINTER_DEREFERENCE_COUNT (unary `*` on an object pointer, `->`, a
  // subscript of a pointer value) and GLOBAL_ACCESS_COUNT (references to
  // variables of file scope, `extern` ones included, local `static` excluded).
  int64_t mutations = 0;
  int64_t dereferences = 0;
  int64_t globalAccesses = 0;
  // ADR-046: the callee of each evaluated call that names a function (`f(x)`,
  // `(*f)(x)`), in walk order, Clang's `__builtin_` functions left out; and
  // the calls whose callee is no function declaration (through a pointer).
  std::vector<const clang::FunctionDecl *> calls;
  int64_t indirectCalls = 0;
  bool covered() const { return issues.empty(); }
};

// Internal only. Coverage describes evaluation-context handling, not spelling
// origin, Clang/PP status, or public availability. Requires a valid definition.
FunctionEvaluation evaluateFunction(const clang::FunctionDecl &fn);

} // namespace lcm
#endif
