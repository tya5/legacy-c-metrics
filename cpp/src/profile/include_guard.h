#ifndef LCM_PROFILE_INCLUDE_GUARD_H
#define LCM_PROFILE_INCLUDE_GUARD_H

#include "llvm/ADT/StringRef.h"

namespace lcm {

// ADR-002 (clarification), ADR-047: does Clang recognize the include guard of
// a file, that is, record a controlling macro for it? Clang preprocesses
// `text` as a lone file of GNU C17 on a fixed target, with no header found
// (an `#include` is an ignored error), so the answer depends on the bytes
// alone. The guard is then the group that opens at the file's first token.
bool clangRecognizesIncludeGuard(llvm::StringRef text);

} // namespace lcm

#endif
