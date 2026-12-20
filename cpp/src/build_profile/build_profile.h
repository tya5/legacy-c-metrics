#ifndef LCM_BUILD_PROFILE_H
#define LCM_BUILD_PROFILE_H

#include "llvm/ADT/StringRef.h"
#include "llvm/Support/JSON.h"

#include <optional>
#include <string>
#include <vector>

namespace lcm {

struct BuildProfile {
  struct File {
    llvm::StringRef path, content;
  };
  struct Macro {
    llvm::StringRef name;
    std::optional<llvm::StringRef> definition;
  };
  std::string target;
  llvm::StringRef directory;
  std::vector<llvm::StringRef> includeRoots;
  std::vector<Macro> macros;
  std::vector<File> files;
  llvm::StringRef mainPath;
  llvm::StringRef mainContent;

  enum class TargetCheck { KnownArchitecture, InitializeInFrontend };
  static std::optional<BuildProfile>
  parse(const llvm::json::Object &data, llvm::StringRef mainPath,
        TargetCheck check = TargetCheck::KnownArchitecture);
  // Internal direct callers may not have passed through parse().
  bool hasValidSnapshotInputs() const;
  static bool isValidIncludeRoot(llvm::StringRef root);
  std::string nativePath(llvm::StringRef relative) const;
};

} // namespace lcm
#endif
