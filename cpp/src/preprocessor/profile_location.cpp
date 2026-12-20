#include "preprocessor/profile_location.h"

#include "clang/Basic/SourceManager.h"

#include <algorithm>

namespace lcm {

using namespace clang;
using llvm::json::Array;
using llvm::json::Object;

std::string portableProfilePath(llvm::StringRef path) {
#ifdef _WIN32
  auto posix = path.str();
  std::replace(posix.begin(), posix.end(), '\\', '/');
  if (posix.size() > 2 && posix[1] == ':')
    return posix.substr(2);
  return posix;
#else
  return path.str();
#endif
}

Object profilePoint(const SourceManager &sm, SourceLocation fileLoc,
                    ProfilePointKind *kind) {
  const auto recordKind = [kind](ProfilePointKind value) {
    if (kind)
      *kind = value;
  };
  if (fileLoc.isValid() && fileLoc.isFileID()) {
    if (const auto file = sm.getFileEntryRefForID(sm.getFileID(fileLoc))) {
      recordKind(ProfilePointKind::File);
      const auto [id, offset] = sm.getDecomposedLoc(fileLoc);
      return Object{
          {"kind", "file"},
          {"path", portableProfilePath(file->getName())},
          {"position",
           Array{static_cast<int64_t>(sm.getLineNumber(id, offset)),
                 static_cast<int64_t>(sm.getColumnNumber(id, offset))}}};
    }
    // Pseudo-file names are meaningful only for non-file buffers. A #line
    // alias must not replace a physical FileEntry's provenance.
    if (sm.isWrittenInBuiltinFile(fileLoc)) {
      recordKind(ProfilePointKind::Builtin);
      return Object{{"kind", "builtin"}};
    }
    if (sm.isWrittenInCommandLineFile(fileLoc)) {
      recordKind(ProfilePointKind::CommandLine);
      return Object{{"kind", "command_line"}};
    }
  }
  recordKind(ProfilePointKind::Unresolved);
  return Object{{"kind", "unresolved"}};
}

} // namespace lcm
