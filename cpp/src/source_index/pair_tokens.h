#ifndef LCM_SOURCE_INDEX_PAIR_TOKENS_H
#define LCM_SOURCE_INDEX_PAIR_TOKENS_H

#include "source_index/directives.h"

#include <optional>
#include <vector>

namespace lcm {

/// The tokens of the range of a (`{`, `}`) pair that S counts (ADR-025
/// supplement, Issue #65). `range` runs from the `{` to the `}`; `condition`
/// is the pair's node of `index.pairConditions`.
///
/// A group of which some arm is among the arms the pair needs keeps only those
/// arms; the arms it does not need belong to other pairs. A group that none of
/// the pair's arms are in keeps all its arms. A group the range cuts keeps the
/// one arm the range holds and no directives. Returns nothing when `range` has
/// no conditional directive, which is then counted as it is.
std::optional<std::vector<SourceToken>>
selectPairTokens(llvm::ArrayRef<SourceToken> range, const SourceIndex &index,
                 std::uint32_t condition);

} // namespace lcm

#endif
