#ifndef LCM_SOURCE_INDEX_SOURCE_INDEX_H
#define LCM_SOURCE_INDEX_SOURCE_INDEX_H

#include "llvm/ADT/StringRef.h"

#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace lcm {

struct LineMetrics {
  int64_t loc = 0;
  int64_t bloc = 0;
  int64_t cloc = 0;
  int64_t sloc = 0;
};

struct PreprocessorMetrics {
  int64_t branches = 0;
  int64_t elifs = 0;
  int64_t depth = 0;
  int64_t complexity = 1;
  const char *depthReason = nullptr;
  const char *complexityReason = nullptr;
};

using Position = std::array<uint32_t, 2>;
struct SourceRange {
  Position start;
  Position end;
};
enum class ComplexityFailureKind {
  UnprovenSyntax,
  VaryingRole,
  StateLimit,
  FrameLimit
};
struct ComplexityFailure {
  ComplexityFailureKind kind;
  SourceRange range;
};
struct BranchComplexity {
  static constexpr std::string_view formula = "LCM-BC-v1";
  std::optional<int64_t> value;
  std::optional<ComplexityFailure> failure;
};
// Zero-based starts of physical tokens, never presumed locations or the
// inclusive ends of the corresponding SourceRange.
struct DefinitionAnchors {
  std::size_t declaration;
  std::size_t name;
  std::size_t bodyOpen;
  std::size_t bodyClose;
};

struct SourceFunction {
  std::string name;
  std::string signature;
  std::vector<Position> conditionPath;
  SourceRange range;
  BranchComplexity complexity;
  DefinitionAnchors anchors;
};
struct SourceDiagnostic {
  const char *code;
  std::string message;
  SourceRange range;
};
struct SourceIndex {
  LineMetrics lines;
  PreprocessorMetrics pp;
  std::vector<SourceFunction> functions;
  std::vector<SourceDiagnostic> diagnostics;
};

/// Classifies the physical lines of `text` (ADR-004 "基本行・関数カウント") by
/// raw-lexing it as GNU C17 with comments retained (ADR-006).
/// The same unexpanded token stream is used for P and function boundaries.
SourceIndex indexSource(llvm::StringRef text);

} // namespace lcm

#endif
