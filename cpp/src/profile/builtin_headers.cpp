#include "profile/builtin_headers.h"

#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/Path.h"
#include "llvm/Support/VirtualFileSystem.h"

#include <stdexcept>
#include <string>
#include <vector>

namespace lcm {
namespace {

// A path no host file shares in practice. Below it, the host's files are
// never consulted.
#if defined(_WIN32)
constexpr llvm::StringLiteral kResourceDir = "C:\\lcm-builtin\\clang\\18";
#else
constexpr llvm::StringLiteral kResourceDir = "/lcm-builtin/clang/18";
#endif

// The embedded headers as files below kResourceDir, built once and shared by
// every analysis; never changed afterwards.
llvm::IntrusiveRefCntPtr<llvm::vfs::InMemoryFileSystem> builtinFileSystem() {
  static const auto fs = [] {
    static std::vector<std::string> contents(kBuiltinHeaderCount);
    llvm::IntrusiveRefCntPtr<llvm::vfs::InMemoryFileSystem> files(
        new llvm::vfs::InMemoryFileSystem);
    // getRealPath needs a working directory; every path given is absolute.
    if (files->setCurrentWorkingDirectory(kResourceDir))
      throw std::logic_error("cannot set up the builtin headers");
    for (std::size_t n = 0; n < kBuiltinHeaderCount; ++n) {
      const auto &header = kBuiltinHeaders[n];
      auto &bytes = contents[n];
      bytes.reserve(header.size);
      for (std::size_t chunk = 0; chunk < header.chunkCount; ++chunk)
        bytes += header.chunks[chunk];
      llvm::SmallString<128> path(kResourceDir);
      llvm::sys::path::append(path, header.path);
      llvm::sys::path::native(path);
      files->addFile(
          path, 0,
          llvm::MemoryBuffer::getMemBuffer(bytes, path,
                                           /*RequiresNullTerminator=*/true));
    }
    return files;
  }();
  return fs;
}

// The host's files, except below kResourceDir, where only the embedded
// headers are.
class AnalysisFileSystem final : public llvm::vfs::ProxyFileSystem {
public:
  AnalysisFileSystem()
      : ProxyFileSystem(llvm::vfs::createPhysicalFileSystem()),
        builtin(builtinFileSystem()) {}

  llvm::ErrorOr<llvm::vfs::Status> status(const llvm::Twine &path) override {
    return isBuiltinPath(path) ? builtin->status(path)
                               : ProxyFileSystem::status(path);
  }

  llvm::ErrorOr<std::unique_ptr<llvm::vfs::File>>
  openFileForRead(const llvm::Twine &path) override {
    return isBuiltinPath(path) ? builtin->openFileForRead(path)
                               : ProxyFileSystem::openFileForRead(path);
  }

  llvm::vfs::directory_iterator dir_begin(const llvm::Twine &dir,
                                          std::error_code &ec) override {
    return isBuiltinPath(dir) ? builtin->dir_begin(dir, ec)
                              : ProxyFileSystem::dir_begin(dir, ec);
  }

  std::error_code
  getRealPath(const llvm::Twine &path,
              llvm::SmallVectorImpl<char> &output) const override {
    return isBuiltinPath(path) ? builtin->getRealPath(path, output)
                               : ProxyFileSystem::getRealPath(path, output);
  }

  std::error_code isLocal(const llvm::Twine &path, bool &result) override {
    return isBuiltinPath(path) ? builtin->isLocal(path, result)
                               : ProxyFileSystem::isLocal(path, result);
  }

private:
  llvm::IntrusiveRefCntPtr<llvm::vfs::InMemoryFileSystem> builtin;
};

} // namespace

// Clang names the builtin headers by absolute paths it builds from the
// resource directory.
bool isBuiltinPath(const llvm::Twine &path) {
  llvm::SmallString<256> native;
  path.toVector(native);
  llvm::sys::path::native(native);
  const llvm::StringRef p = native;
  return p.starts_with(kResourceDir) &&
         (p.size() == kResourceDir.size() ||
          llvm::sys::path::is_separator(p[kResourceDir.size()]));
}

llvm::StringRef builtinResourceDir() { return kResourceDir; }

llvm::IntrusiveRefCntPtr<llvm::vfs::FileSystem> analysisFileSystem() {
  return llvm::makeIntrusiveRefCnt<AnalysisFileSystem>();
}

} // namespace lcm
