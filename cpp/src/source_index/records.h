#ifndef LCM_SOURCE_INDEX_RECORDS_H
#define LCM_SOURCE_INDEX_RECORDS_H

#include "source_index/directives.h"

#include "clang/Basic/LangOptions.h"

namespace lcm {

/// ADR-054: the `struct`/`union` definitions written in the file, nested ones
/// and those inside function bodies included, found in the unexpanded tokens
/// with every conditional arm read once, and the shape metrics of their
/// members. Sets `result.records` and `result.recordsUndetermined`.
void findRecords(llvm::ArrayRef<SourceToken> tokens,
                 const clang::LangOptions &language, SourceIndex &result);

} // namespace lcm

#endif
