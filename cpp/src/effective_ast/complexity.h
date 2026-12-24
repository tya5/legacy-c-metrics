#ifndef LCM_EFFECTIVE_AST_COMPLEXITY_H
#define LCM_EFFECTIVE_AST_COMPLEXITY_H

#include "effective_ast/evaluation.h"

#include <cstdint>
#include <optional>
#include <string>
#include <utility>
#include <vector>

namespace lcm {

enum class PointOrigin { Source, MacroBody, BuiltinOrGenerated, Unresolved };

struct OriginCounts {
  int64_t source = 0;
  int64_t macroBody = 0;
  int64_t builtinOrGenerated = 0;
  int64_t unresolved = 0;

  void add(PointOrigin origin);
  int64_t total() const {
    return source + macroBody + builtinOrGenerated + unresolved;
  }
};

struct PhysicalEvaluationIssue {
  EvaluationUncertainty reason;
  // The physical file and zero-based byte offset, if established by Clang.
  std::optional<std::pair<std::string, unsigned>> location;
};

struct EffectiveComplexity {
  std::optional<OriginCounts> observed;
  // ADR-002: points whose activation is selected_conditional_arm. An
  // attribute of counted points, never added to the origin total.
  int64_t conditionalActive = 0;
  // ADR-002 macro_trace_coverage: unresolved points whose location is a
  // macro expansion. A subset of observed->unresolved.
  int64_t unresolvedMacro = 0;
  std::vector<PhysicalEvaluationIssue> issues;

  std::optional<int64_t> exact() const {
    return observed && issues.empty() ? std::optional{observed->total()}
                                      : std::nullopt;
  }
};

// An empty observation is absent evidence, not a zero-point function.
EffectiveComplexity
summarizeEffective(OriginCounts counts, int64_t conditionalActive,
                   int64_t unresolvedMacro,
                   std::vector<PhysicalEvaluationIssue> issues);

} // namespace lcm
#endif
