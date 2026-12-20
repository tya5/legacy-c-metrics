#ifndef LCM_FUNCTION_CORRESPONDENCE_COMPLEXITY_H
#define LCM_FUNCTION_CORRESPONDENCE_COMPLEXITY_H

#include "effective_ast/complexity.h"
#include "source_index/source_index.h"

#include <string_view>

namespace lcm {

enum class Gate { NotEvaluated, Failed, Passed };

struct ComplexityDifference {
  Gate astObserved = Gate::NotEvaluated;
  Gate correspondenceObserved = Gate::NotEvaluated;
  Gate uniquePair = Gate::NotEvaluated;
  Gate sourceExact = Gate::NotEvaluated;
  Gate effectiveObserved = Gate::NotEvaluated;
  Gate effectiveExact = Gate::NotEvaluated;
  Gate sourceFormulaPresent = Gate::NotEvaluated;
  Gate effectiveFormulaPresent = Gate::NotEvaluated;
  Gate sameFormula = Gate::NotEvaluated;
  std::optional<int64_t> value;
};

// matched denotes the already-proved correspondence, never a guessed pair.
// An empty formula tag means that its producer supplied no explicit version.
ComplexityDifference compareComplexity(bool astObserved,
                                       bool correspondenceObserved,
                                       std::optional<int64_t> source,
                                       std::string_view sourceFormula,
                                       const EffectiveComplexity *matched,
                                       std::string_view effectiveFormula);

struct SourceComplexityComparison {
  BranchComplexity source;
  std::optional<std::size_t>
      effectiveIndex; // Into ProfileComplexity::effective.
  ComplexityDifference difference;
};

struct EffectiveFunctionComplexity {
  std::string name; // Display context only, never the correspondence key.
  EffectiveComplexity evidence;
};

struct ProfileComplexity {
  bool astObserved = false;
  bool correspondenceObserved = false;
  std::vector<EffectiveFunctionComplexity> effective;
  // Aligned with the immutable supplied IndexedMain's source functions, not
  // the AST's ordinal or the ordinal of the matching pairs.
  std::vector<SourceComplexityComparison> source;
};

} // namespace lcm
#endif
