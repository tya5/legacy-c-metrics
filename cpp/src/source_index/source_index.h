#ifndef LCM_SOURCE_INDEX_SOURCE_INDEX_H
#define LCM_SOURCE_INDEX_SOURCE_INDEX_H

#include "llvm/ADT/StringRef.h"

#include <array>
#include <cstdint>
#include <string>
#include <vector>

namespace lcm {

struct LineMetrics {
  int64_t loc = 0;
  int64_t bloc = 0;
  int64_t cloc = 0;
  int64_t sloc = 0;
};

using Position = std::array<uint32_t, 2>;
struct SourceRange {
  Position start;
  Position end;
};
struct SourceFunction {
  std::string name;
  std::string signature;
  std::vector<Position> conditionPath;
  SourceRange range;
};
struct SourceDiagnostic {
  const char *code;
  std::string message;
  SourceRange range;
};
struct SourceIndex {
  LineMetrics lines;
  std::vector<SourceFunction> functions;
  std::vector<SourceDiagnostic> diagnostics;
};

/// Classifies the physical lines of `text` (ADR-004 "基本行・関数カウント") by
/// raw-lexing it as GNU C17 with comments retained (ADR-006).
/// The same unexpanded token stream is used for function boundaries (ADR-001).
SourceIndex indexSource(llvm::StringRef text);

} // namespace lcm

#endif
