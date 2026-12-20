#ifndef LCM_SOURCE_INDEX_FUNCTION_BOUNDARIES_H
#define LCM_SOURCE_INDEX_FUNCTION_BOUNDARIES_H

#include "source_index/source_index.h"
#include "clang/Basic/TokenKinds.h"
#include "llvm/ADT/ArrayRef.h"

namespace lcm {

struct SourceToken {
  clang::tok::TokenKind kind;
  llvm::StringRef spelling;
  SourceRange range;
  bool startOfLine;
};

/// Directive-aware structural scan of unexpanded, non-comment tokens.
void findFunctions(llvm::ArrayRef<SourceToken> tokens, SourceIndex &result);

} // namespace lcm

#endif
