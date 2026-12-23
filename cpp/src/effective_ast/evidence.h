#ifndef LCM_EFFECTIVE_AST_EVIDENCE_H
#define LCM_EFFECTIVE_AST_EVIDENCE_H

#include "effective_ast/complexity.h"

#include "clang/Basic/SourceLocation.h"

#include <utility>
#include <vector>

namespace clang {
class ASTContext;
class FunctionDecl;
} // namespace clang

namespace lcm {

// Matched conditional directive pairs in the main file, as byte offsets.
using ConditionalRanges = std::vector<std::pair<unsigned, unsigned>>;

struct FunctionEvidence {
  const clang::FunctionDecl *definition;
  EffectiveComplexity complexity;
};

struct AstEvidence {
  // Definitions whose name is expanded in the main file, in TU order.
  std::vector<FunctionEvidence> functions;
  // Outer expansion locations of points whose spelling origin is unresolved.
  std::vector<clang::SourceLocation> unresolved;
};

AstEvidence collectAstEvidence(clang::ASTContext &ctx,
                               ConditionalRanges conditions);

} // namespace lcm
#endif
