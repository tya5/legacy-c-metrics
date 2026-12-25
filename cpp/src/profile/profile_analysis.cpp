#include "profile/profile_analysis.h"

#include "effective_ast/evidence.h"
#include "function_correspondence/profile_evidence.h"
#include "profile/compile_invocation.h"

#include "clang/AST/ASTConsumer.h"
#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/Basic/Builtins.h"
#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/DiagnosticLex.h"
#include "clang/Basic/FileManager.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Frontend/CompilerInstance.h"
#include "clang/Frontend/CompilerInvocation.h"
#include "clang/Lex/Lexer.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Preprocessor.h"
#include "clang/Parse/ParseAST.h"
#include "llvm/ADT/DenseMap.h"
#include "llvm/ADT/StringExtras.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/Path.h"
#include "llvm/Support/SHA256.h"
#include "llvm/Support/VirtualFileSystem.h"

#include <algorithm>
#include <map>
#include <stdexcept>

namespace lcm {
namespace {

using namespace clang;
using Interval = std::pair<unsigned, unsigned>; // [begin, end) in main bytes

std::string absolutePath(const FileManager &files, llvm::StringRef name) {
  llvm::SmallString<256> path(name);
  files.makeAbsolutePath(path);
  llvm::sys::path::remove_dots(path, /*remove_dot_dot=*/true);
  llvm::sys::path::native(path);
  return path.str().str();
}

// Conditional groups and the arms this profile skipped, in the main file.
struct MainConditionals {
  ConditionalRanges groups;
  std::vector<Interval> skipped;
};

class ConditionalCallbacks final : public PPCallbacks {
public:
  ConditionalCallbacks(const SourceManager &sm, MainConditionals &out)
      : sm(sm), out(out) {}

  void Endif(SourceLocation end, SourceLocation start) override {
    if (inMain(start) && inMain(end))
      out.groups.emplace_back(sm.getFileOffset(start), sm.getFileOffset(end));
  }

  void SourceRangeSkipped(clang::SourceRange range, SourceLocation) override {
    if (inMain(range.getBegin()) && inMain(range.getEnd()))
      out.skipped.emplace_back(sm.getFileOffset(range.getBegin()),
                               sm.getFileOffset(range.getEnd()));
  }

private:
  bool inMain(SourceLocation loc) const {
    return loc.isValid() && loc.isFileID() && sm.isWrittenInMainFile(loc);
  }

  const SourceManager &sm;
  MainConditionals &out;
};

// Does `loc` map to a location in a file (not a scratch, built-in or
// command-line buffer)?
bool fileLocation(const SourceManager &sm, SourceLocation loc) {
  if (loc.isInvalid())
    return false;
  loc = sm.getFileLoc(loc);
  return loc.isValid() && loc.isFileID() &&
         sm.getFileEntryRefForID(sm.getFileID(loc));
}

// M_UNRESOLVED_EXPANSION_COUNT. An expansion belongs to the main file when it
// happens while the main file is the file being lexed (expansions nested in
// other expansions included), independent of the range being checked.
class ExpansionCallbacks final : public PPCallbacks {
public:
  ExpansionCallbacks(const Preprocessor &pp, int64_t &unresolved)
      : pp(pp), unresolved(unresolved) {}

  void MacroExpands(const Token &, const MacroDefinition &,
                    clang::SourceRange range, const MacroArgs *) override {
    const auto *lexer = pp.getCurrentFileLexer();
    const auto &sm = pp.getSourceManager();
    if (!lexer || lexer->getFileID() != sm.getMainFileID())
      return;
    const auto begin = range.getBegin();
    const auto end = range.getEnd();
    if (!fileLocation(sm, begin) || !fileLocation(sm, end) ||
        sm.getFileID(sm.getFileLoc(begin)) != sm.getFileID(sm.getFileLoc(end)))
      ++unresolved;
  }

private:
  const Preprocessor &pp;
  int64_t &unresolved;
};

void locate(const SourceManager &sm, SourceLocation loc,
            ProfileDiagnostic &diagnostic) {
  loc = sm.getFileLoc(loc);
  if (loc.isInvalid())
    return;
  const auto [id, offset] = sm.getDecomposedLoc(loc);
  const auto file = sm.getFileEntryRefForID(id);
  if (!file)
    return;
  diagnostic.path = absolutePath(sm.getFileManager(), file->getName());
  diagnostic.position.emplace(sm.getLineNumber(id, offset),
                              sm.getColumnNumber(id, offset));
}

// Every error withholds E for the whole TU (ADR-016); warnings are ignored by
// the invocation.
class FrontendDiagnostics final : public DiagnosticConsumer {
public:
  explicit FrontendDiagnostics(std::vector<ProfileDiagnostic> &out)
      : out(out) {}

  ProfileDiagnosticCode errorCode = ProfileDiagnosticCode::FrontendError;
  bool missingHeader = false;

  void HandleDiagnostic(DiagnosticsEngine::Level level,
                        const Diagnostic &info) override {
    DiagnosticConsumer::HandleDiagnostic(level, info);
    if (level < DiagnosticsEngine::Error)
      return;
    const auto id = info.getID();
    const bool missing =
        id == diag::err_pp_file_not_found ||
        id == diag::err_pp_file_not_found_angled_include_not_fatal ||
        id == diag::err_pp_file_not_found_typo_not_fatal;
    missingHeader |= missing;
    llvm::SmallString<128> message;
    info.FormatDiagnostic(message);
    ProfileDiagnostic diagnostic{
        missing ? ProfileDiagnosticCode::MissingHeader : errorCode, true,
        message.str().str(), std::nullopt, std::nullopt};
    if (info.hasSourceManager())
      locate(info.getSourceManager(), info.getLocation(), diagnostic);
    out.push_back(std::move(diagnostic));
  }

private:
  std::vector<ProfileDiagnostic> &out;
};

std::vector<ProfileDependency> dependencies(const SourceManager &sm) {
  std::map<std::string, std::string> read;
  for (auto it = sm.fileinfo_begin(); it != sm.fileinfo_end(); ++it) {
    const auto data = it->second->getBufferDataIfLoaded();
    if (!data)
      continue;
    read.emplace(absolutePath(sm.getFileManager(), it->first.getName()),
                 llvm::toHex(llvm::SHA256::hash(llvm::arrayRefFromStringRef(*data)),
                             /*LowerCase=*/true));
  }
  std::vector<ProfileDependency> result;
  for (auto &[path, hash] : read)
    result.push_back({path, hash});
  return result;
}

EffectiveValue effectiveValue(const EffectiveComplexity &complexity) {
  const auto total = complexity.exact();
  if (!total)
    return EffectiveUnavailable::UnresolvedEffectiveStructure;
  const auto &origins = *complexity.observed;
  const EffectiveCounts counts{*total,
                               origins.source,
                               origins.macroBody,
                               origins.builtinOrGenerated,
                               origins.unresolved,
                               complexity.conditionalActive,
                               complexity.unresolvedMacro};
  // ADR-002: E_TOTAL = E_SOURCE + E_MACRO_BODY + E_BUILTIN_OR_GENERATED +
  // E_UNRESOLVED; E_CONDITIONAL_ACTIVE_COUNT is never added.
  if (counts.total != counts.source + counts.macroBody +
                          counts.builtinOrGenerated + counts.unresolved)
    throw std::logic_error("E total differs from the sum of its origins");
  if (counts.unresolvedMacro > counts.unresolved)
    throw std::logic_error("more unresolved macro points than unresolved");
  return counts;
}

// A main-file location of `loc`, following includes back to the main file.
std::optional<unsigned> mainOffset(const SourceManager &sm,
                                   SourceLocation loc) {
  loc = sm.getExpansionLoc(loc);
  while (loc.isValid() && sm.getFileID(loc) != sm.getMainFileID())
    loc = sm.getIncludeLoc(sm.getFileID(loc));
  if (loc.isInvalid())
    return std::nullopt;
  return sm.getFileOffset(loc);
}

// One-based line and byte column, lines split at LF as in the S index.
Position position(llvm::StringRef bytes, unsigned offset) {
  const auto before = bytes.take_front(offset);
  const auto lineStart = before.rfind('\n') + 1; // npos + 1 == 0
  return {static_cast<uint32_t>(before.count('\n') + 1),
          static_cast<uint32_t>(offset - lineStart + 1)};
}

SourceRange mainRange(const SourceManager &sm, const LangOptions &lang,
                      llvm::StringRef bytes, const FunctionDecl &fn) {
  const auto begin = mainOffset(sm, fn.getBeginLoc());
  // The last character of the outermost expansion: a definition generated by
  // a macro ends at the invocation's closing parenthesis.
  const auto endLoc = sm.getExpansionRange(fn.getEndLoc()).getEnd();
  auto end = mainOffset(sm, endLoc);
  if (!begin || !end)
    throw std::logic_error("main-file definition without a main-file range");
  if (sm.getFileID(endLoc) == sm.getMainFileID())
    if (const auto length = Lexer::MeasureTokenLength(endLoc, sm, lang))
      *end += length - 1;
  return {position(bytes, *begin), position(bytes, *end)};
}

bool skipped(const std::vector<Interval> &ranges, std::size_t offset) {
  return std::any_of(ranges.begin(), ranges.end(), [&](const Interval &r) {
    return r.first <= offset && offset < r.second;
  });
}

} // namespace

bool ProfileAnalysis::complete() const {
  return std::none_of(diagnostics.begin(), diagnostics.end(),
                      [](const auto &d) { return d.error; });
}

ProfileAnalysis analyzeProfile(const ProfileInput &input,
                               const IndexedMain &main) {
  ProfileAnalysis result;
  const auto &functions = main.index().functions;
  const auto withhold = [&](EffectiveUnavailable reason) {
    result.source.assign(functions.size(), {reason, std::nullopt});
    return std::move(result);
  };

  llvm::IntrusiveRefCntPtr<llvm::vfs::FileSystem> fs(
      llvm::vfs::createPhysicalFileSystem().release());
  if (fs->setCurrentWorkingDirectory(input.directory))
    throw std::runtime_error("cannot enter the compile directory");
  std::vector<std::string> rejections;
  auto invocation = createCompileInvocation(input, fs, rejections);
  if (!invocation) {
    for (auto &message : rejections)
      result.diagnostics.push_back({ProfileDiagnosticCode::UnsupportedCompilerFlag,
                                    true, std::move(message), std::nullopt,
                                    std::nullopt});
    return withhold(EffectiveUnavailable::UnsupportedCompilerFlag);
  }

  FrontendDiagnostics consumer(result.diagnostics);
  CompilerInstance compiler;
  compiler.setInvocation(std::move(invocation));
  compiler.createDiagnostics(&consumer, /*ShouldOwnClient=*/false);
  // An unknown target or ABI in the command is a rejected argument.
  consumer.errorCode = ProfileDiagnosticCode::UnsupportedCompilerFlag;
  if (!compiler.createTarget())
    return withhold(EffectiveUnavailable::UnsupportedCompilerFlag);
  consumer.errorCode = ProfileDiagnosticCode::FrontendError;

  compiler.createFileManager(fs);
  compiler.createSourceManager(compiler.getFileManager());
  auto &sm = compiler.getSourceManager();
  auto entry = compiler.getFileManager().getFileRef(input.path);
  if (!entry) {
    llvm::consumeError(entry.takeError());
    throw std::runtime_error("cannot open the main file");
  }
  // Clang parses the same bytes the S/P index was computed from; headers come
  // from the real filesystem.
  sm.overrideFileContents(*entry, llvm::MemoryBuffer::getMemBuffer(
                                      main.bytes(), input.path, false));
  sm.setMainFileID(sm.createFileID(*entry, SourceLocation(), SrcMgr::C_User));
  compiler.createPreprocessor(TU_Complete);
  auto &pp = compiler.getPreprocessor();
  // ADR-019: what FrontendAction::BeginSourceFile does for a compilation.
  // Without it no __builtin_* name is known and its use is a frontend error.
  pp.getBuiltinInfo().initializeBuiltins(pp.getIdentifierTable(),
                                         pp.getLangOpts());
  MainConditionals conditionals;
  pp.addPPCallbacks(std::make_unique<ConditionalCallbacks>(sm, conditionals));
  int64_t unresolvedExpansions = 0;
  pp.addPPCallbacks(
      std::make_unique<ExpansionCallbacks>(pp, unresolvedExpansions));
  compiler.createASTContext();
  compiler.setASTConsumer(std::make_unique<ASTConsumer>());
  compiler.createSema(TU_Complete, nullptr);
  ParseAST(compiler.getSema());
  pp.EndSourceFile();
  result.dependencies = dependencies(sm);
  if (compiler.getDiagnostics().hasErrorOccurred())
    return withhold(consumer.missingHeader
                        ? EffectiveUnavailable::MissingHeader
                        : EffectiveUnavailable::FrontendError);

  result.unresolvedExpansions = unresolvedExpansions;
  auto &ctx = compiler.getASTContext();
  auto evidence = collectAstEvidence(ctx, std::move(conditionals.groups));
  for (const auto loc : evidence.unresolved) {
    ProfileDiagnostic diagnostic{
        ProfileDiagnosticCode::UnresolvedOrigin, false,
        "Clang did not establish the spelling origin of this point",
        std::nullopt, std::nullopt};
    locate(sm, loc, diagnostic);
    result.diagnostics.push_back(std::move(diagnostic));
  }

  llvm::DenseMap<const FunctionDecl *, std::size_t> observed;
  for (std::size_t i = 0; i < evidence.functions.size(); ++i)
    observed.try_emplace(evidence.functions[i].definition, i);
  llvm::DenseMap<std::size_t, std::size_t> candidates;
  llvm::DenseMap<std::size_t, std::size_t> definitionOf;
  const auto matching = matchDefinitions(
      ctx, main, [&](const FunctionDecl &fn, std::size_t candidate) {
        const auto found = observed.find(&fn);
        if (found != observed.end()) {
          candidates.try_emplace(candidate, found->second);
          definitionOf.try_emplace(found->second, candidate);
        }
      });
  if (!matching.astObserved)
    throw std::logic_error("definition evidence missing after a clean parse");

  result.source.assign(functions.size(),
                       {EffectiveUnavailable::UnmatchedFunction, std::nullopt});
  std::vector<bool> paired(evidence.functions.size(), false);
  for (const auto &pair : matching.pairs) {
    const auto found = candidates.find(pair.effectiveIndex);
    if (found == candidates.end())
      throw std::logic_error("paired definition without E evidence");
    const auto &fn = evidence.functions[found->second];
    result.source[pair.sourceIndex] = {effectiveValue(fn.complexity),
                                       fn.definition->getNameAsString()};
    paired[found->second] = true;
  }
  // ADR-016: an unmatched S function in an arm this profile skipped does not
  // exist in this profile.
  for (std::size_t i = 0; i < functions.size(); ++i)
    if (std::holds_alternative<EffectiveUnavailable>(result.source[i].value) &&
        std::get<EffectiveUnavailable>(result.source[i].value) ==
            EffectiveUnavailable::UnmatchedFunction &&
        skipped(conditionals.skipped, functions[i].anchors.declaration))
      result.source[i].value = EffectiveUnavailable::NotApplicable;
  for (std::size_t i = 0; i < evidence.functions.size(); ++i) {
    if (paired[i])
      continue;
    const auto &fn = *evidence.functions[i].definition;
    const auto definition = definitionOf.find(i);
    if (definition == definitionOf.end())
      throw std::logic_error("E definition without correspondence evidence");
    std::optional<WrittenBraces> written;
    if (const auto &braces = matching.definitions[definition->second].braces) {
      const auto at = [&](std::size_t offset) {
        return position(main.bytes(), static_cast<unsigned>(offset));
      };
      written = WrittenBraces{at(braces->open), at(braces->close)};
    }
    result.effectiveOnly.push_back(
        {fn.getNameAsString(),
         mainRange(sm, ctx.getLangOpts(), main.bytes(), fn), written,
         effectiveValue(evidence.functions[i].complexity)});
  }
  return result;
}

} // namespace lcm
