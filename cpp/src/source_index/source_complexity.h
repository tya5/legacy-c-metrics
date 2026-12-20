#ifndef LCM_SOURCE_INDEX_SOURCE_COMPLEXITY_H
#define LCM_SOURCE_INDEX_SOURCE_COMPLEXITY_H

#include "source_index/directives.h"

namespace lcm {

// `body` includes the opening and closing braces already proven by #12.
BranchComplexity scanBranchComplexity(llvm::ArrayRef<SourceToken> body);

} // namespace lcm

#endif
