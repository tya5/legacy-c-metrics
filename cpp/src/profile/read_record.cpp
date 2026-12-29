#include "profile/read_record.h"

#include "profile/builtin_headers.h"

#include "clang/Basic/IdentifierTable.h"
#include "clang/Lex/MacroInfo.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Token.h"
#include "llvm/ADT/STLExtras.h"
#include "llvm/ADT/StringExtras.h"
#include "llvm/Support/FileSystem.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/Path.h"
#include "llvm/Support/Process.h"
#include "llvm/Support/SHA256.h"

#include <algorithm>

namespace lcm {
namespace {

// ADR-056: the variables Clang 18's driver reads in a way that can change
// preprocessing (the Darwin SDK and deployment target, the date of
// __DATE__/__TIME__/__TIMESTAMP__). The engine reads no other variable. The
// record names each of them, set or not, so that a reader of the record needs
// no list of its own.
constexpr llvm::StringLiteral kEnvironment[] = {
    "DRIVERKIT_DEPLOYMENT_TARGET", "IPHONEOS_DEPLOYMENT_TARGET",
    "MACOSX_DEPLOYMENT_TARGET",    "SDKROOT",
    "SOURCE_DATE_EPOCH",           "TVOS_DEPLOYMENT_TARGET",
    "WATCHOS_DEPLOYMENT_TARGET",   "XROS_DEPLOYMENT_TARGET",
};

std::string sha256(llvm::StringRef bytes) {
  return llvm::toHex(llvm::SHA256::hash(llvm::arrayRefFromStringRef(bytes)),
                     /*LowerCase=*/true);
}

// A recorded open: the bytes Clang reads through it are the file's answer.
class RecordedFile final : public llvm::vfs::File {
public:
  RecordedFile(std::unique_ptr<llvm::vfs::File> inner,
               llvm::IntrusiveRefCntPtr<RecordingFileSystem> owner,
               std::string path)
      : inner(std::move(inner)), owner(std::move(owner)),
        path(std::move(path)) {}

  llvm::ErrorOr<llvm::vfs::Status> status() override { return inner->status(); }
  llvm::ErrorOr<std::string> getName() override { return inner->getName(); }
  llvm::ErrorOr<std::unique_ptr<llvm::MemoryBuffer>>
  getBuffer(const llvm::Twine &name, int64_t fileSize,
            bool requiresNullTerminator, bool isVolatile) override {
    auto buffer =
        inner->getBuffer(name, fileSize, requiresNullTerminator, isVolatile);
    if (buffer)
      owner->read(path, (*buffer)->getBuffer());
    return buffer;
  }
  std::error_code close() override { return inner->close(); }

private:
  std::unique_ptr<llvm::vfs::File> inner;
  llvm::IntrusiveRefCntPtr<RecordingFileSystem> owner;
  std::string path;
};

// `path` relative to the first of `roots` it is below ("." for the root
// itself), otherwise unchanged.
std::string relative(const std::vector<std::string> &roots,
                     llvm::StringRef path) {
  for (const auto &root : roots) {
    if (path == root)
      return ".";
    llvm::SmallString<256> prefix(root);
    if (prefix.empty() || !llvm::sys::path::is_separator(prefix.back()))
      prefix += llvm::sys::path::get_separator();
    if (path.starts_with(prefix))
      return path.drop_front(prefix.size()).str();
  }
  return path.str();
}

class Callbacks final : public clang::PPCallbacks {
public:
  explicit Callbacks(ReadRecord &record) : record(record) {}

  void MacroExpands(const clang::Token &name,
                    const clang::MacroDefinition &definition,
                    clang::SourceRange, const clang::MacroArgs *) override {
    const auto *info = definition.getMacroInfo();
    if (!info || !info->isBuiltinMacro())
      return;
    const auto spelled = name.getIdentifierInfo()->getName();
    if (spelled == "__DATE__")
      record.uncacheable.insert(Uncacheable::Date);
    else if (spelled == "__TIME__")
      record.uncacheable.insert(Uncacheable::Time);
    else if (spelled == "__TIMESTAMP__")
      record.uncacheable.insert(Uncacheable::Timestamp);
  }

private:
  ReadRecord &record;
};

} // namespace

RecordingFileSystem::RecordingFileSystem(
    llvm::IntrusiveRefCntPtr<FileSystem> base)
    : ProxyFileSystem(std::move(base)) {}

std::string RecordingFileSystem::key(const llvm::Twine &path) const {
  llvm::SmallString<256> absolute;
  path.toVector(absolute);
  if (makeAbsolute(absolute))
    throw std::runtime_error("cannot make a queried path absolute");
  // `..` stays: below a symlink it is not the lexical parent.
  llvm::sys::path::remove_dots(absolute, /*remove_dot_dot=*/false);
  llvm::sys::path::native(absolute);
  return absolute.str().str();
}

llvm::ErrorOr<llvm::vfs::Status>
RecordingFileSystem::status(const llvm::Twine &path) {
  auto result = ProxyFileSystem::status(path);
  auto asked = key(path);
  if (!isBuiltinPath(asked))
    contents.try_emplace(std::move(asked),
                         Contents{!result                 ? Kind::Missing
                                  : result->isDirectory() ? Kind::Directory
                                                          : Kind::File,
                                  std::nullopt});
  return result;
}

llvm::ErrorOr<std::unique_ptr<llvm::vfs::File>>
RecordingFileSystem::openFileForRead(const llvm::Twine &path) {
  auto file = ProxyFileSystem::openFileForRead(path);
  auto asked = key(path);
  if (isBuiltinPath(asked))
    return file;
  if (!file) {
    contents.try_emplace(std::move(asked), Contents{Kind::Missing, {}});
    return file;
  }
  const auto opened = (*file)->status();
  contents.try_emplace(
      asked,
      Contents{opened && opened->isDirectory() ? Kind::Directory : Kind::File,
               std::nullopt});
  return std::unique_ptr<llvm::vfs::File>(
      std::make_unique<RecordedFile>(std::move(*file), this, std::move(asked)));
}

llvm::vfs::directory_iterator
RecordingFileSystem::dir_begin(const llvm::Twine &dir, std::error_code &ec) {
  auto asked = key(dir);
  if (!isBuiltinPath(asked) && !listings.count(asked)) {
    std::error_code error;
    std::vector<std::string> names;
    for (auto entry = getUnderlyingFS().dir_begin(dir, error);
         !error && entry != llvm::vfs::directory_iterator();
         entry.increment(error))
      names.push_back(llvm::sys::path::filename(entry->path()).str());
    std::optional<std::string> answer;
    if (!error) {
      llvm::sort(names);
      std::string joined;
      for (const auto &name : names) {
        joined += name;
        joined += '\0';
      }
      answer = sha256(joined);
    }
    listings.emplace(std::move(asked), std::move(answer));
  }
  return ProxyFileSystem::dir_begin(dir, ec);
}

std::error_code
RecordingFileSystem::getRealPath(const llvm::Twine &path,
                                 llvm::SmallVectorImpl<char> &output) const {
  const auto error = ProxyFileSystem::getRealPath(path, output);
  auto asked = key(path);
  if (isBuiltinPath(asked))
    return error;
  std::optional<std::string> resolved;
  if (!error) {
    llvm::SmallString<256> real(output.begin(), output.end());
    llvm::sys::path::native(real);
    resolved = real.str().str();
  }
  realPaths.try_emplace(std::move(asked), std::move(resolved));
  return error;
}

std::error_code
RecordingFileSystem::setCurrentWorkingDirectory(const llvm::Twine &path) {
  (void)status(path);
  return ProxyFileSystem::setCurrentWorkingDirectory(path);
}

void RecordingFileSystem::read(const std::string &path, llvm::StringRef bytes) {
  auto &file = contents.at(path);
  if (file.kind == Kind::File && !file.sha256)
    file.sha256 = sha256(bytes);
}

void RecordingFileSystem::complete(ReadRecord &record, llvm::StringRef root,
                                   llvm::StringRef mainPath,
                                   llvm::StringRef mainBytes) {
  auto &main = contents[key(mainPath)];
  main = {Kind::File, sha256(mainBytes)};
  // The root as given and as resolved; questions are asked in either form.
  std::vector<std::string> roots;
  const auto addRoot = [&](std::string path) {
    while (path.size() > 1 && llvm::sys::path::is_separator(path.back()) &&
           llvm::sys::path::root_path(path) != path)
      path.pop_back();
    if (!llvm::is_contained(roots, path))
      roots.push_back(std::move(path));
  };
  addRoot(key(root));
  llvm::SmallString<256> real;
  if (!llvm::sys::fs::real_path(root, real)) {
    llvm::sys::path::native(real);
    addRoot(real.str().str());
  }
  for (auto &[path, file] : contents) {
    if (file.kind == Kind::File && !file.sha256) {
      // Only its status was asked: the answer is still its content.
      auto bytes = getUnderlyingFS().getBufferForFile(path);
      if (bytes)
        file.sha256 = sha256((*bytes)->getBuffer());
      else
        file.kind = Kind::Missing;
    }
    record.probes.push_back(
        {relative(roots, path),
         file.kind == Kind::File      ? ProbeAnswer::File
         : file.kind == Kind::Missing ? ProbeAnswer::Missing
                                      : ProbeAnswer::Directory,
         file.kind == Kind::File ? *file.sha256 : std::string()});
  }
  for (const auto &[path, resolved] : realPaths)
    record.probes.push_back(
        resolved ? Probe{relative(roots, path), ProbeAnswer::RealPath,
                         relative(roots, *resolved)}
                 : Probe{relative(roots, path), ProbeAnswer::Missing, {}});
  for (const auto &[path, listing] : listings)
    record.probes.push_back(
        listing ? Probe{relative(roots, path), ProbeAnswer::Listing, *listing}
                : Probe{relative(roots, path), ProbeAnswer::Missing, {}});
  llvm::sort(record.probes);
  record.probes.erase(std::unique(record.probes.begin(), record.probes.end()),
                      record.probes.end());
  for (const auto name : kEnvironment)
    record.environment.push_back({name.str(), llvm::sys::Process::GetEnv(name)});
}

std::unique_ptr<clang::PPCallbacks> readRecordCallbacks(ReadRecord &record) {
  return std::make_unique<Callbacks>(record);
}

} // namespace lcm
