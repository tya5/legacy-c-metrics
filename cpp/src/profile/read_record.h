#ifndef LCM_PROFILE_READ_RECORD_H
#define LCM_PROFILE_READ_RECORD_H

#include "llvm/ADT/IntrusiveRefCntPtr.h"
#include "llvm/ADT/StringRef.h"
#include "llvm/Support/VirtualFileSystem.h"

#include <map>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <tuple>
#include <vector>

namespace clang {
class PPCallbacks;
}

namespace lcm {

// ADR-056: one file-system question the engine asked while analysing a
// translation unit and its answer: the file's content (SHA-256 of its bytes),
// no such path, a directory, (asked for its real path) the resolved path, or
// (asked to list it) the directory's entries: the SHA-256 of their names,
// sorted bytewise, each followed by a NUL byte.
enum class ProbeAnswer { File, Missing, Directory, RealPath, Listing };

struct Probe {
  std::string path; // Relative to the root below it, otherwise absolute.
  ProbeAnswer answer;
  // File, Listing: the lowercase hex SHA-256; RealPath: the resolved path,
  // relative to the root below it; otherwise empty.
  std::string value;
  auto key() const { return std::tie(path, answer, value); }
  bool operator<(const Probe &other) const { return key() < other.key(); }
  bool operator==(const Probe &other) const { return key() == other.key(); }
};

// ADR-056: why the result can depend on inputs no recorded answer covers.
enum class Uncacheable { Date, Time, Timestamp };

// ADR-056: a variable of Clang's driver that can change preprocessing, and its
// value; none when it is not set.
struct EnvironmentValue {
  std::string name;
  std::optional<std::string> value;
};

// ADR-056: what one translation unit's result depends on besides its
// compile command.
struct ReadRecord {
  std::vector<Probe> probes;                 // Sorted and distinct.
  std::vector<EnvironmentValue> environment; // Every such variable, by name.
  std::set<Uncacheable> uncacheable;
};

// The analysis file system `base`, recording every question about a path
// outside the embedded builtin headers (ADR-037: they are part of the engine
// version).
class RecordingFileSystem final : public llvm::vfs::ProxyFileSystem {
public:
  explicit RecordingFileSystem(llvm::IntrusiveRefCntPtr<FileSystem> base);

  llvm::ErrorOr<llvm::vfs::Status> status(const llvm::Twine &path) override;
  llvm::ErrorOr<std::unique_ptr<llvm::vfs::File>>
  openFileForRead(const llvm::Twine &path) override;
  llvm::vfs::directory_iterator dir_begin(const llvm::Twine &dir,
                                          std::error_code &ec) override;
  std::error_code
  getRealPath(const llvm::Twine &path,
              llvm::SmallVectorImpl<char> &output) const override;
  // Entering a directory asks whether it is one.
  std::error_code
  setCurrentWorkingDirectory(const llvm::Twine &path) override;

  // The bytes Clang read from `path` (the absolute key of a recorded open).
  void read(const std::string &path, llvm::StringRef bytes);

  // The questions asked so far, with the main file (absolute) answered by
  // `mainBytes`, the bytes Clang parsed; paths below `root` relative to it.
  void complete(ReadRecord &record, llvm::StringRef root,
                llvm::StringRef mainPath, llvm::StringRef mainBytes);

private:
  std::string key(const llvm::Twine &path) const;

  enum class Kind { File, Missing, Directory };
  struct Contents {
    Kind kind;
    std::optional<std::string> sha256; // Of a file, once read.
  };
  std::map<std::string, Contents> contents;
  // The resolved path; none when it could not be resolved.
  mutable std::map<std::string, std::optional<std::string>> realPaths;
  // The listing's SHA-256; none when the directory could not be listed.
  std::map<std::string, std::optional<std::string>> listings;
};

// Preprocessor callbacks noting in `record` the builtin macros whose value
// does not come from the files and the command (ADR-056).
std::unique_ptr<clang::PPCallbacks> readRecordCallbacks(ReadRecord &record);

} // namespace lcm
#endif
