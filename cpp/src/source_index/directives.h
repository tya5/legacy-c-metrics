#ifndef LCM_SOURCE_INDEX_DIRECTIVES_H
#define LCM_SOURCE_INDEX_DIRECTIVES_H

#include "source_index/source_index.h"
#include "clang/Basic/TokenKinds.h"
#include "llvm/ADT/ArrayRef.h"

#include <optional>

namespace lcm {

struct SourceToken {
  clang::tok::TokenKind kind;
  llvm::StringRef spelling;
  SourceRange range;
  bool startOfLine;
  std::size_t physicalStart;
};

enum class DirectiveKind {
  If,
  Ifdef,
  Ifndef,
  Elif,
  Else,
  Endif,
  UnsupportedConditional,
  Other
};

struct Directive {
  DirectiveKind kind;
  llvm::ArrayRef<SourceToken> tokens; // Includes hash and, if present, name.

  SourceRange range() const {
    return {tokens.front().range.start, tokens.back().range.end};
  }
  llvm::ArrayRef<SourceToken> operands() const { return tokens.drop_front(2); }
};

// Returns a single logical directive at the front, including continued lines.
// The raw lexer supplies logical line starts and cleaned spellings, while
// SourceToken ranges always refer to the original physical source.
std::optional<Directive> directiveAt(llvm::ArrayRef<SourceToken> remaining);

void countPreprocessorStructure(llvm::ArrayRef<SourceToken> tokens,
                                SourceIndex &result);

} // namespace lcm

#endif
