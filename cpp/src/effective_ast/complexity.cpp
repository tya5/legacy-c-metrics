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
                   std::vector<PhysicalEvaluationIssue> issues) {
  return {counts.total() > 0 ? std::optional{counts} : std::nullopt,
          conditionalActive, std::move(issues)};
}

} // namespace lcm
