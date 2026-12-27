#include "profile/include_guard.h"

#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/FileManager.h"
#include "clang/Basic/LangStandard.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Basic/TargetInfo.h"
#include "clang/Frontend/CompilerInstance.h"
#include "clang/Lex/HeaderSearch.h"
#include "clang/Lex/Preprocessor.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/VirtualFileSystem.h"
#include "llvm/TargetParser/Triple.h"

#include <memory>
#include <stdexcept>
#include <string>
#include <vector>

namespace lcm {

bool clangRecognizesIncludeGuard(llvm::StringRef text) {
  using namespace clang;
  // The file is the only one the file system has.
  constexpr const char *path = "/lcm-input/input.h";
  llvm::IntrusiveRefCntPtr<llvm::vfs::InMemoryFileSystem> files(
      new llvm::vfs::InMemoryFileSystem);
  files->addFile(path, 0, llvm::MemoryBuffer::getMemBufferCopy(text, path));

  CompilerInstance compiler;
  compiler.createDiagnostics(new IgnoringDiagConsumer, /*ShouldOwnClient=*/true);
  // A fixed target, so the answer is the same on every host.
  const llvm::Triple triple("x86_64-unknown-linux-gnu");
  std::vector<std::string> includes;
  LangOptions::setLangDefaults(compiler.getLangOpts(), Language::C, triple,
                               includes, LangStandard::lang_gnu17);
  compiler.getTargetOpts().Triple = triple.str();
  if (!compiler.createTarget())
    throw std::runtime_error("no target for the include guard check");
  compiler.createFileManager(files);
  compiler.createSourceManager(compiler.getFileManager());
  auto entry = compiler.getFileManager().getFileRef(path);
  if (!entry) {
    llvm::consumeError(entry.takeError());
    throw std::runtime_error("cannot open the include guard check input");
  }
  auto &sm = compiler.getSourceManager();
  sm.setMainFileID(sm.createFileID(*entry, SourceLocation(), SrcMgr::C_User));
  compiler.createPreprocessor(TU_Complete);
  auto &pp = compiler.getPreprocessor();
  pp.EnterMainSourceFile();
  Token token;
  do
    pp.Lex(token);
  while (token.isNot(tok::eof));
  const auto *info = pp.getHeaderSearchInfo().getExistingFileInfo(*entry);
  return info && info->ControllingMacro;
}

} // namespace lcm
