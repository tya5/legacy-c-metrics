#ifndef LCM_SOURCE_INDEX_HALSTEAD_H
#define LCM_SOURCE_INDEX_HALSTEAD_H

#include "source_index/directives.h"

#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/IdentifierTable.h"
#include "clang/Basic/LangOptions.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Basic/TargetInfo.h"

#include <cstdint>
#include <memory>
#include <string>

namespace lcm {

// ADR-052: N = operators + operands as written, n = distinct ones, of one
// function's range; Volume = N * log2(n) is taken by the reader of these.
struct HalsteadCounts {
  int64_t length = 0;
  int64_t vocabulary = 0;
};

// Reads the tokens of one file the way ADR-052 and the Halstead section of
// the decisions describe: operators by spelling, identifiers by spelling,
// literals by type and value as Clang reads them.
class HalsteadMeter {
public:
  // `fileStart` is the location of the first byte of the file the tokens come
  // from; `diagnostics` receives the literal parsers' diagnostics, which are
  // ignored.
  HalsteadMeter(const clang::SourceManager &sources,
                clang::SourceLocation fileStart,
                const clang::LangOptions &language,
                clang::DiagnosticsEngine &diagnostics);

  // The tokens from the declaration start to the closing brace of the body
  // (ADR-022), directives left out.
  HalsteadCounts measure(llvm::ArrayRef<SourceToken> tokens,
                         const DefinitionAnchors &anchors);

private:
  const clang::TargetInfo &target();
  // A key that is equal for two literals of the same type and value.
  std::string literalKey(const SourceToken &token);
  std::string numericKey(const SourceToken &token);
  std::string textKey(const SourceToken &token);

  const clang::SourceManager &sources;
  clang::SourceLocation fileStart;
  const clang::LangOptions &language;
  clang::DiagnosticsEngine &diagnostics;
  clang::IdentifierTable identifiers;
  std::unique_ptr<clang::TargetInfo> targetInfo;
};

} // namespace lcm

#endif
