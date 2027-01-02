#ifndef LCM_SOURCE_INDEX_FINGERPRINTS_H
#define LCM_SOURCE_INDEX_FINGERPRINTS_H

#include "source_index/directives.h"

namespace lcm {

// ADR-119: the fingerprint of every function of `result` (its written tokens,
// every arm and the directives included) and of the text outside them: one per
// outer declaration and one per directive line. `tokens` is the whole file.
void fingerprintTokens(llvm::ArrayRef<SourceToken> tokens, SourceIndex &result);

} // namespace lcm

#endif
