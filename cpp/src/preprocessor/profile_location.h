#ifndef LCM_PROFILE_LOCATION_H
#define LCM_PROFILE_LOCATION_H

#include "clang/Basic/SourceLocation.h"
#include "llvm/Support/JSON.h"

namespace clang {
class SourceManager;
}

namespace lcm {

enum class ProfilePointKind { File, Builtin, CommandLine, Unresolved };

std::string portableProfilePath(llvm::StringRef path);
llvm::json::Object profilePoint(const clang::SourceManager &sm,
                                clang::SourceLocation fileLoc,
                                ProfilePointKind *kind = nullptr);

} // namespace lcm
#endif
