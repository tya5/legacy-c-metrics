#ifndef LCM_EFFECTIVE_AST_EVIDENCE_H
#define LCM_EFFECTIVE_AST_EVIDENCE_H

#include "effective_ast/complexity.h"

#include "clang/Basic/SourceLocation.h"

#include "llvm/ADT/STLFunctionalExtras.h"

#include <map>
#include <utility>
#include <vector>

namespace clang {
class ASTContext;
class FunctionDecl;
} // namespace clang

namespace lcm {

// Matched conditional directive pairs in one file inclusion, as byte offsets.
using ConditionalRanges = std::vector<std::pair<unsigned, unsigned>>;
// The conditional groups of the analyzed files, per inclusion.
using FileConditions = std::map<clang::FileID, ConditionalRanges>;
// Is this inclusion one of an analyzed file?
using AnalyzedFile = llvm::function_ref<bool(clang::FileID)>;

struct FunctionEvidence {
  const clang::FunctionDecl *definition;
  EffectiveComplexity complexity;
};

struct AstEvidence {
  // Definitions whose name is expanded in an analyzed file, in TU order.
  std::vector<FunctionEvidence> functions;
  // Outer expansion locations of points whose spelling origin is unresolved.
  std::vector<clang::SourceLocation> unresolved;
};

AstEvidence collectAstEvidence(clang::ASTContext &ctx, AnalyzedFile analyzed,
                               FileConditions conditions);

} // namespace lcm
#endif
