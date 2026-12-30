#ifndef LCM_SOURCE_INDEX_DIRECTIVES_H
#define LCM_SOURCE_INDEX_DIRECTIVES_H

#include "source_index/source_index.h"
#include "clang/Basic/TokenKinds.h"
#include "llvm/ADT/ArrayRef.h"
#include "llvm/ADT/SmallVector.h"

#include <cstdint>
#include <optional>

namespace lcm {

// One record per non-comment token of the file, so it holds only what the
// scans read. Byte offsets are 32-bit like the columns of a Position: an
// index is built only for files below 4 GiB (indexSource).
struct SourceToken {
  llvm::StringRef spelling;
  SourceRange range;
  std::uint32_t physicalStart;
  // The raw extent [rawStart, physicalEnd), leading line splices included.
  std::uint32_t rawStart;
  std::uint32_t physicalEnd;
  clang::tok::TokenKind kind;
  bool startOfLine;
  // Whitespace or a comment separates it from the previous token.
  bool leadingSpace;
};
static_assert(sizeof(SourceToken) == 48, "one token record is 48 bytes");

enum class DirectiveKind {
  If,
  Ifdef,
  Ifndef,
  Elif,
  // ADR-034: `#elifdef X` and `#elifndef X`, an #elif arm whose operand is
  // a macro name as for #ifdef/#ifndef.
  ElifDefined,
  Else,
  Define,
  Endif,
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

// The conditional arms, in source order (ADR-027). `end` is the file's size.
std::vector<ConditionalArm>
collectConditionalArms(llvm::ArrayRef<SourceToken> tokens, std::size_t end);

// ADR-047: the lines of `lineCount` physical lines that are inside a
// conditional arm, and those inside an arm of a group other than the file's
// first top-level group. An arm's lines follow the last physical line of the
// directive that opens it and precede the first physical line of the next
// directive of its group; an unclosed arm runs to the end of the file, and a
// stray `#else`/`#elif`/`#endif` opens and closes nothing.
struct ArmLines {
  std::vector<bool> inAnyArm;
  std::vector<bool> outsideFirstGroup;
  bool opensWithGuardShape = false;
};
ArmLines collectArmLines(llvm::ArrayRef<SourceToken> tokens,
                         std::size_t lineCount);

// The `#define` directives with a name, in source order (ADR-026).
std::vector<SourceMacro>
collectMacroDefinitions(llvm::ArrayRef<SourceToken> tokens);

// A `#define` directive's operands (the name first) without its replacement
// list, and the parameters' names: `...` alone is `__VA_ARGS__`, `name...` is
// name.
struct MacroHead {
  std::size_t body = 1; // Where the replacement list starts in the operands.
  bool functionLike = false;
  // None when the parameter list is not closed.
  std::optional<int64_t> parameters;
  llvm::SmallVector<llvm::StringRef, 8> names;
};
MacroHead macroHead(llvm::ArrayRef<SourceToken> operands);

// P metrics of the conditional directives physically inside one function
// (declaration start .. closing brace, ADR-004). `tokens` is the whole file.
PreprocessorMetrics measureFunctionPreprocessor(llvm::ArrayRef<SourceToken> tokens,
                                                const DefinitionAnchors &anchors);

} // namespace lcm

#endif
