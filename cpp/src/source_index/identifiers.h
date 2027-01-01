#ifndef LCM_SOURCE_INDEX_IDENTIFIERS_H
#define LCM_SOURCE_INDEX_IDENTIFIERS_H

#include "source_index/directives.h"

#include "clang/Basic/LangOptions.h"

namespace lcm {

/// ADR-102: the identifiers written in the file, every conditional arm read
/// once, where they can name a variable or a function. Left out are C's
/// keywords, a name after `.` or `->`, the tokens of directives other than a
/// `#define`'s replacement list, the macro's parameters in that list, and the
/// names in the heads of `result.functions`. Sets `result.identifiers` and, for
/// the ones in a replacement list, `result.macroBodies` (ADR-114); the functions
/// must be known.
void collectIdentifiers(llvm::ArrayRef<SourceToken> tokens,
                        const clang::LangOptions &language,
                        SourceIndex &result);

} // namespace lcm

#endif
