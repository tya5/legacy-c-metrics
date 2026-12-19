#ifndef LCM_SOURCE_INDEX_LINE_METRICS_H
#define LCM_SOURCE_INDEX_LINE_METRICS_H

#include "llvm/ADT/StringRef.h"

#include <cstdint>

namespace lcm {

struct LineMetrics {
  int64_t loc = 0;
  int64_t bloc = 0;
  int64_t cloc = 0;
  int64_t sloc = 0;
};

/// Classifies the physical lines of `text` (ADR-004 "基本行・関数カウント") by
/// raw-lexing it as GNU C17 with comments retained (ADR-006).
LineMetrics countLines(llvm::StringRef text);

} // namespace lcm

#endif
