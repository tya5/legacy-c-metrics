#ifndef LCM_SOURCE_INDEX_PHYSICAL_TOKEN_H
#define LCM_SOURCE_INDEX_PHYSICAL_TOKEN_H

#include "llvm/ADT/StringRef.h"

#include <cstddef>

namespace lcm {

// `raw` is exactly one token's source extent. Clang can include leading
// phase-2 splices in this extent. Do not treat arbitrary whitespace as part
// of a token, and do not strip splices from the middle of its written text.
inline std::size_t leadingSpliceBytes(llvm::StringRef raw) {
  std::size_t first = 0;
  while (first < raw.size() && raw[first] == '\\') {
    const auto newline = raw.find_first_not_of(" \t\v\f\r", first + 1);
    if (newline == llvm::StringRef::npos || raw[newline] != '\n' ||
        newline == raw.size() - 1)
      break;
    first = newline + 1;
  }
  return first;
}

} // namespace lcm

#endif
