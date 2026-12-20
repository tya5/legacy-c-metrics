#ifndef LCM_SOURCE_INDEX_FUNCTION_BOUNDARIES_H
#define LCM_SOURCE_INDEX_FUNCTION_BOUNDARIES_H

#include "source_index/directives.h"

namespace lcm {

/// Directive-aware structural scan of unexpanded, non-comment tokens.
void findFunctions(llvm::ArrayRef<SourceToken> tokens, SourceIndex &result);

} // namespace lcm

#endif
