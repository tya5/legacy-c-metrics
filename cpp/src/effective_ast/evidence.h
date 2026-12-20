#ifndef LCM_EFFECTIVE_AST_EVIDENCE_H
#define LCM_EFFECTIVE_AST_EVIDENCE_H

#include "effective_ast/complexity.h"
#include "llvm/ADT/STLFunctionalExtras.h"
#include "llvm/Support/JSON.h"

#include <utility>
#include <vector>

namespace clang {
class ASTContext;
class FunctionDecl;
} // namespace clang

namespace lcm {

// Matched conditional directive pairs in the main file, as byte offsets.
using ConditionalRanges = std::vector<std::pair<unsigned, unsigned>>;

using ComplexityObserver =
    llvm::function_ref<void(const clang::FunctionDecl &, EffectiveComplexity)>;

llvm::json::Array collectAstEvidence(clang::ASTContext &ctx,
                                     ConditionalRanges conditions,
                                     llvm::json::Array &diagnostics,
                                     ComplexityObserver observe = nullptr);

} // namespace lcm
#endif
