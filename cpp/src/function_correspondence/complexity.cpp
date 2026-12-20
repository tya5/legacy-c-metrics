#include "function_correspondence/complexity.h"

namespace lcm {

ComplexityDifference compareComplexity(bool astObserved,
                                       bool correspondenceObserved,
                                       std::optional<int64_t> source,
                                       std::string_view sourceFormula,
                                       const EffectiveComplexity *matched,
                                       std::string_view effectiveFormula) {
  ComplexityDifference result;
  const auto gate = [](bool passed) {
    return passed ? Gate::Passed : Gate::Failed;
  };
  result.sourceExact = gate(source.has_value());
  result.sourceFormulaPresent = gate(!sourceFormula.empty());
  result.astObserved = gate(astObserved);
  if (!astObserved)
    return result;
  result.correspondenceObserved = gate(correspondenceObserved);
  if (!correspondenceObserved)
    return result;
  result.uniquePair = gate(matched != nullptr);
  if (!matched)
    return result;
  result.effectiveFormulaPresent = gate(!effectiveFormula.empty());
  if (result.sourceFormulaPresent == Gate::Passed &&
      result.effectiveFormulaPresent == Gate::Passed)
    result.sameFormula = gate(sourceFormula == effectiveFormula);
  result.effectiveObserved = gate(matched->observed.has_value());
  if (!matched->observed)
    return result;
  const auto effective = matched->exact();
  result.effectiveExact = gate(effective.has_value());
  if (source && effective && result.sameFormula == Gate::Passed)
    result.value = *effective - *source;
  return result;
}

} // namespace lcm
