#include "effective_ast/complexity.h"

namespace lcm {

void OriginCounts::add(PointOrigin origin) {
  switch (origin) {
  case PointOrigin::Source:
    ++source;
    break;
  case PointOrigin::MacroBody:
    ++macroBody;
    break;
  case PointOrigin::BuiltinOrGenerated:
    ++builtinOrGenerated;
    break;
  case PointOrigin::Unresolved:
    ++unresolved;
    break;
  }
}

EffectiveComplexity
summarizeEffective(OriginCounts counts, int64_t conditionalActive,
                   int64_t unresolvedMacro,
                   std::vector<PhysicalEvaluationIssue> issues) {
  return {counts.total() > 0 ? std::optional{counts} : std::nullopt,
          conditionalActive, unresolvedMacro, std::move(issues)};
}

} // namespace lcm
