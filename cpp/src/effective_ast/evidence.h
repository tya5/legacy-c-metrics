#ifndef LCM_EFFECTIVE_AST_EVIDENCE_H
#define LCM_EFFECTIVE_AST_EVIDENCE_H

#include "llvm/Support/JSON.h"

#include <utility>
#include <vector>

namespace clang {
class ASTContext;
}

namespace lcm {

// Matched conditional directive pairs in the main file, as byte offsets.
using ConditionalRanges = std::vector<std::pair<unsigned, unsigned>>;

llvm::json::Array collectAstEvidence(clang::ASTContext &ctx,
                                     ConditionalRanges conditions,
                                     llvm::json::Array &diagnostics);

} // namespace lcm
#endif
