#include "preprocessor/profile_trace.h"

#include "effective_ast/evidence.h"
#include "function_correspondence/complexity.h"
#include "function_correspondence/profile_evidence.h"
#include "preprocessor/conditional_evidence.h"
#include "preprocessor/profile_location.h"
#include "preprocessor/replay_evidence.h"
#include "preprocessor/restricted_profile.h"

#include "clang/AST/ASTConsumer.h"
#include "clang/AST/Decl.h"

#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/DiagnosticLex.h"
#include "clang/Basic/FileManager.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Basic/TargetInfo.h"
#include "clang/Basic/TargetOptions.h"
#include "clang/Frontend/CompilerInstance.h"
#include "clang/Frontend/CompilerInvocation.h"
#include "clang/Lex/HeaderSearch.h"
#include "clang/Lex/HeaderSearchOptions.h"
#include "clang/Lex/Lexer.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Preprocessor.h"
#include "clang/Lex/PreprocessorOptions.h"
#include "clang/Parse/ParseAST.h"
#include "clang/Sema/Sema.h"
#include "llvm/ADT/DenseMap.h"
#include "llvm/ADT/DenseSet.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/VirtualFileSystem.h"

#include <stdexcept>

namespace lcm {
namespace {

using namespace clang;
using llvm::json::Array;
using llvm::json::Object;
using llvm::json::Value;

class TraceCallbacks final : public PPCallbacks {
public:
  TraceCallbacks(Preprocessor &pp, Array &events, ConditionalRanges &conditions)
      : pp(pp), sm(pp.getSourceManager()), events(events),
        conditions(conditions) {}

  void InclusionDirective(SourceLocation hash, const Token &,
                          llvm::StringRef name, bool, CharSourceRange,
                          OptionalFileEntryRef file, llvm::StringRef,
                          llvm::StringRef, const Module *,
                          SrcMgr::CharacteristicKind) override {
    events.push_back(Object{
        {"kind", "include"},
        {"name", name.str()},
        {"location", profilePoint(sm, sm.getFileLoc(hash))},
        {"resolved_path",
         file ? Value(portableProfilePath(file->getName())) : Value(nullptr)}});
  }

  void MacroDefined(const Token &name,
                    const MacroDirective *directive) override {
    const auto loc =
        sm.getSpellingLoc(directive->getMacroInfo()->getDefinitionLoc());
    if (loc.isValid() && sm.getFileEntryRefForID(sm.getFileID(loc)))
      events.push_back(
          Object{{"kind", "macro_definition"},
                 {"name", name.getIdentifierInfo()->getName().str()},
                 {"location", profilePoint(sm, loc)}});
  }

  void MacroExpands(const Token &name, const MacroDefinition &definition,
                    clang::SourceRange range, const MacroArgs *) override {
    const auto invocation = name.getLocation();
    const auto &macro = *definition.getMacroInfo();
    const auto def = macro.getDefinitionLoc();
    Array callers;
    // The immediate expansion ranges are the source manager's provenance,
    // not a synthetic stack inferred from callback order or macro names.
    for (auto loc = invocation; loc.isMacroID();
         loc = sm.getImmediateMacroCallerLoc(loc))
      callers.push_back(writtenRange(sm.getImmediateExpansionRange(loc)));
    events.push_back(Object{
        {"kind", "macro_expansion"},
        {"name", name.getIdentifierInfo()->getName().str()},
        {"definition", macro.isBuiltinMacro()
                           ? Object{{"kind", "builtin"}}
                           : profilePoint(sm, sm.getSpellingLoc(def))},
        {"invocation", writtenRange(CharSourceRange::getTokenRange(range))},
        {"callers", std::move(callers)}});
  }

  void If(SourceLocation loc, clang::SourceRange,
          ConditionValueKind value) override {
    condition("if", loc, value);
  }
  void Elif(SourceLocation loc, clang::SourceRange, ConditionValueKind value,
            SourceLocation) override {
    condition("elif", loc, value);
  }
  void Ifdef(SourceLocation loc, const Token &,
             const MacroDefinition &md) override {
    condition("ifdef", loc, md ? CVK_True : CVK_False);
  }
  void Ifndef(SourceLocation loc, const Token &,
              const MacroDefinition &md) override {
    condition("ifndef", loc, md ? CVK_False : CVK_True);
  }

  void Endif(SourceLocation end, SourceLocation start) override {
    if (start.isFileID() && end.isFileID() && sm.isWrittenInMainFile(start) &&
        sm.isWrittenInMainFile(end))
      conditions.emplace_back(sm.getFileOffset(start), sm.getFileOffset(end));
  }

private:
  void condition(llvm::StringRef directive, SourceLocation loc,
                 ConditionValueKind value) {
    events.push_back(
        Object{{"kind", "condition"},
               {"directive", directive.str()},
               {"location", profilePoint(sm, sm.getFileLoc(loc))},
               {"evaluation", value == CVK_True    ? "true"
                              : value == CVK_False ? "false"
                                                   : "not_evaluated"}});
  }

  Value writtenRange(CharSourceRange range) const {
    auto first = range.getBegin();
    auto last = range.getEnd();
    // Prove a shared spelling context *before* stripping expansion locations.
    // Two points in the same physical file may come from unrelated text, e.g.
    // a macro-produced callee followed by arguments written at the call site.
    // A single macro-body expansion entry maps its contiguous replacement text
    // to its immediate spelling buffer; macro-argument entries don't prove
    // that.
    while (first.isMacroID() || last.isMacroID()) {
      if (!first.isMacroID() || !last.isMacroID() ||
          sm.getFileID(first) != sm.getFileID(last) ||
          !sm.isMacroBodyExpansion(first) || !sm.isMacroBodyExpansion(last))
        return nullptr;
      first = sm.getImmediateSpellingLoc(first);
      last = sm.getImmediateSpellingLoc(last);
    }
    if (first.isInvalid() || last.isInvalid() ||
        sm.getFileID(first) != sm.getFileID(last) ||
        !sm.getFileEntryRefForID(sm.getFileID(first)))
      return nullptr;
    // Char ranges end exclusively; token ranges end at the start of the last
    // token.
    const auto length =
        range.isTokenRange()
            ? Lexer::MeasureTokenLength(last, sm, pp.getLangOpts())
            : 0;
    if (range.isTokenRange() && length == 0)
      return nullptr;
    last = last.getLocWithOffset(static_cast<int>(length) - 1);
    if (sm.getFileID(first) != sm.getFileID(last) ||
        sm.isBeforeInTranslationUnit(last, first))
      return nullptr;
    return Object{{"start", profilePoint(sm, first)},
                  {"end", profilePoint(sm, last)}};
  }

  const Preprocessor &pp;
  const SourceManager &sm;
  Array &events;
  ConditionalRanges &conditions;
};

class TraceDiagnostics final : public DiagnosticConsumer {
public:
  TraceDiagnostics(Array &pp, Array &ast) : pp(pp), ast(ast) {}

  // Observe the diagnostic ID only during createTarget; forwarding is
  // unchanged.
  bool *unknownTargetDuringInitialization = nullptr;
  std::vector<unsigned> *trialErrorIds = nullptr;

  void HandleDiagnostic(DiagnosticsEngine::Level level,
                        const Diagnostic &info) override {
    DiagnosticConsumer::HandleDiagnostic(level, info);
    if (level < DiagnosticsEngine::Error)
      return;
    if (unknownTargetDuringInitialization &&
        info.getID() == diag::err_target_unknown_triple)
      *unknownTargetDuringInitialization = true;
    llvm::SmallString<128> message;
    info.FormatDiagnostic(message);
    const auto id = info.getID();
    if (trialErrorIds)
      trialErrorIds->push_back(id);
    const bool missing =
        id == diag::err_pp_file_not_found ||
        id == diag::err_pp_file_not_found_angled_include_not_fatal ||
        id == diag::err_pp_file_not_found_typo_not_fatal;
    // Clang 18 diagnostic families separate Lexer/PP errors from parser,
    // AST and semantic errors even though one frontend drives both.
    const bool astError = id >= diag::DIAG_START_PARSE;
    (astError ? ast : pp)
        .push_back(Object{
            {"code", missing    ? "missing_header"
                     : astError ? "ast_error"
                                : "preprocessor_error"},
            {"message", message.str().str()},
            {"location", info.hasSourceManager()
                             ? profilePoint(info.getSourceManager(),
                                            info.getSourceManager().getFileLoc(
                                                info.getLocation()))
                             : Object{{"kind", "unresolved"}}}});
  }

private:
  Array &pp;
  Array &ast;
};

struct InternalOutput {
  const IndexedMain &source;
  ProfileCorrespondence *correspondence = nullptr;
  ProfileComplexity *complexity = nullptr;
  ProfileConditionalEvidence *conditional = nullptr;
};

void collectComplexity(ASTContext &ctx, ConditionalRanges conditions,
                       Array &diagnostics, Array &functions,
                       DefinitionMacroEvidence &macros,
                       const IndexedMain &source, ProfileComplexity &result) {
  result.astObserved = true;
  llvm::DenseMap<const FunctionDecl *, std::size_t> observedDefinitions;
  functions = collectAstEvidence(
      ctx, std::move(conditions), diagnostics,
      [&](const FunctionDecl &fn, EffectiveComplexity evidence) {
        const auto index = result.effective.size();
        observedDefinitions.try_emplace(&fn, index);
        result.effective.push_back({fn.getNameAsString(), std::move(evidence)});
      });
  // The matcher numbers its own candidates. At enumeration time map each
  // candidate to the observed function by identity, not by presumed order.
  llvm::DenseMap<std::size_t, std::size_t> matchToObserved;
  const auto matching =
      macros.match(ctx, source, [&](const FunctionDecl &fn, std::size_t index) {
        const auto found = observedDefinitions.find(&fn);
        if (found != observedDefinitions.end())
          matchToObserved.try_emplace(index, found->second);
      });
  result.correspondenceObserved = matching.astObserved;
  for (const auto &pair : matching.pairs) {
    const auto found = matchToObserved.find(pair.effectiveIndex);
    // A proved pair has a Clang definition in this session. Preserve that
    // fact even if the point producer supplied no corresponding evidence.
    if (found == matchToObserved.end()) {
      result.source[pair.sourceIndex].effectiveIndex = result.effective.size();
      result.effective.push_back(
          {matching.definitions[pair.effectiveIndex].name, {}});
    } else {
      result.source[pair.sourceIndex].effectiveIndex = found->second;
    }
  }
}

ReplayInvocationSettings
describeReplayInvocation(const CompilerInvocation &ci) {
  const auto &headers = ci.getHeaderSearchOpts();
  const auto &pp = ci.getPreprocessorOpts();
  const auto &frontend = ci.getFrontendOpts();
  ReplayInvocationSettings result{
      ReplayInvocationSettings::Language::GnuC17,
      {},
      headers.UseBuiltinIncludes != 0,
      headers.UseStandardSystemIncludes != 0,
      headers.UseStandardCXXIncludes != 0,
      pp.UsePredefines,
      !pp.Includes.empty() || !pp.MacroIncludes.empty(),
      !pp.RemappedFiles.empty() || !pp.RemappedFileBuffers.empty(),
      !pp.ImplicitPCHInclude.empty() || !pp.ChainedIncludes.empty() ||
          !pp.PCHThroughHeader.empty() || pp.PCHWithHdrStop ||
          pp.PCHWithHdrStopCreate || pp.PrecompiledPreambleBytes.first != 0,
      !frontend.ModuleMapFiles.empty() || !frontend.ModuleFiles.empty() ||
          !headers.PrebuiltModuleFiles.empty() ||
          !headers.PrebuiltModulePaths.empty(),
      headers.EnablePrebuiltImplicitModules != 0,
      headers.ImplicitModuleMaps != 0,
      !headers.ModuleCachePath.empty(),
      !headers.VFSOverlayFiles.empty()};
  for (const auto &entry : headers.UserEntries)
    result.requestedRoots.push_back(entry.Path);
  return result;
}

ReplayPreprocessorSettings describeReplayPreprocessor(const Preprocessor &pp) {
  const auto &lang = pp.getLangOpts();
  ReplayPreprocessorSettings result{lang.LangStd == LangStandard::lang_gnu17,
                                    lang.C17 != 0,
                                    lang.GNUMode != 0,
                                    lang.CPlusPlus != 0,
                                    lang.ObjC != 0,
                                    lang.Modules != 0,
                                    lang.CPlusPlusModules != 0,
                                    lang.ImplicitModules != 0,
                                    lang.APINotesModules != 0,
                                    pp.getPragmasEnabled(),
                                    {}};
  using Kind = ReplaySearchRootKind;
  for (const DirectoryLookup &root :
       pp.getHeaderSearchInfo().search_dir_range()) {
    auto kind = root.isNormalDir()   ? Kind::Directory
                : root.isHeaderMap() ? Kind::HeaderMap
                : root.isFramework() ? Kind::Framework
                                     : Kind::Unknown;
    auto name = root.getName();
    result.roots.push_back(
        {name.empty() ? std::nullopt : std::optional<std::string>(name.str()),
         kind});
  }
  return result;
}

using Restricted = RestrictedProfileState;

// Check the inputs without resolving a name against the host. Compare the main
// row that will actually populate the VFS, not just BuildProfile::mainContent.
std::optional<Restricted> restrictedInputs(const BuildProfile &profile,
                                           const IndexedMain &source) {
  if (profile.target.empty() || llvm::StringRef(profile.target).contains('\0'))
    return Restricted::InvalidTargetInput;
  if (!profile.hasValidSnapshotInputs())
    return Restricted::InvalidSnapshot;
  for (const auto &file : profile.files)
    if (file.path == profile.mainPath &&
        (file.content != source.bytes() || file.content != profile.mainContent))
      return Restricted::MainBytesMismatch;
  llvm::DenseSet<llvm::StringRef> roots;
  for (auto root : profile.includeRoots) {
    if (!BuildProfile::isValidIncludeRoot(root))
      return Restricted::InvalidRootPath;
    if (!roots.insert(root).second)
      return Restricted::DuplicateRoot;
  }
  return std::nullopt;
}

bool restrictedSettingsMatch(const ReplayEffectiveSettings &settings,
                             Preprocessor &preprocessor,
                             llvm::StringRef workingDirectory) {
  const auto &lang = preprocessor.getLangOpts();
  // These select independent import / early include handling paths in 18.1.8.
  // Check, rather than modifying frontend behavior to bypass the paths.
  if (lang.DebuggerSupport || lang.MSVCCompat ||
      preprocessor.getPreprocessorOpts().SingleFileParseMode ||
      preprocessor.usingPCHWithThroughHeader())
    return false;
  if (!settings.invocation || !settings.vfs || !settings.preprocessor ||
      !settings.externalSources)
    return false;
  const auto &target = settings.target;
  const auto &input = *settings.invocation;
  const auto &pp = *settings.preprocessor;
  const auto &external = *settings.externalSources;
  if (target.initialization != ReplayTargetInitialization::Initialized ||
      !target.actualTriple || *target.actualTriple != target.requestedTriple ||
      settings.vfs->binding != ReplayVfsBinding::SnapshotInMemory ||
      settings.vfs->workingDirectory != workingDirectory.str() ||
      input.builtinHeaders || input.systemHeaders || input.cxxSystemHeaders ||
      !input.predefines || input.forcedIncludes || input.remaps ||
      input.pchOrPreamble || input.explicitModuleInputs ||
      input.prebuiltImplicitModules || input.implicitModuleMaps ||
      input.moduleCachePathConfigured || input.vfsOverlays ||
      !pp.gnu17Standard || !pp.c17 || !pp.gnuMode || pp.cxx || pp.objc ||
      pp.modules || pp.cxxModules || pp.implicitModules || pp.moduleApiNotes ||
      pp.pragmasEnabled || lang.APINotes || lang.ModulesLocalVisibility ||
      lang.ModulesValidateTextualHeaderIncludes || external.ast ||
      external.sema || external.preprocessor ||
      pp.roots.size() != input.requestedRoots.size())
    return false;
  for (std::size_t i = 0; i < pp.roots.size(); ++i) {
    const auto &root = pp.roots[i];
    if (root.kind != ReplaySearchRootKind::Directory || !root.path ||
        *root.path != input.requestedRoots[i])
      return false;
  }
  return true;
}

llvm::json::Object
traceProfileImpl(const BuildProfile &profile, InternalOutput *output,
                 ProfileReplayEvidence *replay = nullptr,
                 RestrictedProfileResult *restricted = nullptr) {
  if (restricted) {
    replay->settings.target.requestedTriple = profile.target;
    if (const auto invalid = restrictedInputs(profile, output->source)) {
      restricted->state = *invalid;
      return {};
    }
  }
  Array events, diagnostics, astDiagnostics, functions;
  ConditionalRanges conditions;
  DefinitionMacroEvidence definitionMacros;
  TraceDiagnostics consumer(diagnostics, astDiagnostics);
  if (restricted)
    consumer.trialErrorIds = &restricted->trialErrorIds;
  CompilerInstance compiler;
  auto invocation = std::make_shared<CompilerInvocation>();
  invocation->getTargetOpts().Triple = profile.target;
  llvm::Triple target(profile.target);
  std::vector<std::string> includes;
  LangOptions::setLangDefaults(invocation->getLangOpts(), Language::C, target,
                               includes, LangStandard::lang_gnu17);
  auto &headerSearch = invocation->getHeaderSearchOpts();
  if (restricted) {
    auto &lang = invocation->getLangOpts();
    lang.Modules = lang.CPlusPlusModules = lang.ImplicitModules = false;
    lang.ModulesLocalVisibility = lang.ModulesValidateTextualHeaderIncludes =
        false;
    lang.APINotes = lang.APINotesModules = false;
    headerSearch.ImplicitModuleMaps =
        headerSearch.EnablePrebuiltImplicitModules = false;
  }
  headerSearch.UseBuiltinIncludes = false;
  headerSearch.UseStandardSystemIncludes = false;
  headerSearch.UseStandardCXXIncludes = false;
  for (const auto root : profile.includeRoots)
    headerSearch.AddPath(profile.nativePath(root), frontend::Angled, false,
                         true);
  for (const auto &macro : profile.macros) {
    if (macro.definition)
      invocation->getPreprocessorOpts().addMacroDef(macro.name.str() + "=" +
                                                    macro.definition->str());
    else
      invocation->getPreprocessorOpts().addMacroUndef(macro.name);
  }

  if (replay) {
    invocation->getPreprocessorOpts().SourceDateEpoch = replay->sourceDateEpoch;
    replay->settings.target.requestedTriple =
        invocation->getTargetOpts().Triple;
    replay->settings.invocation = describeReplayInvocation(*invocation);
  }

  auto fs = llvm::makeIntrusiveRefCnt<llvm::vfs::InMemoryFileSystem>();
  for (const auto &file : profile.files) {
    if (fs->addFile(profile.nativePath(file.path), 0,
                    llvm::MemoryBuffer::getMemBufferCopy(file.content)))
      continue;
    if (restricted) {
      restricted->state = Restricted::InvalidSnapshot;
      return {};
    }
    throw std::runtime_error("could not populate virtual file snapshot");
  }
  const auto virtualCwd = profile.nativePath(".");
  if (fs->setCurrentWorkingDirectory(virtualCwd)) {
    if (restricted) {
      restricted->state = Restricted::InvalidSnapshot;
      return {};
    }
    throw std::runtime_error("invalid virtual working directory");
  }
  if (restricted) {
    for (auto root : profile.includeRoots) {
      const auto status = fs->status(profile.nativePath(root));
      if (!status || !status->isDirectory()) {
        restricted->state =
            status ? Restricted::NonDirectoryRoot : Restricted::MissingRoot;
        return {};
      }
    }
  }
  compiler.setInvocation(std::move(invocation));
  compiler.createDiagnostics(&consumer, false);
  bool unknownTarget = false;
  if (replay)
    consumer.unknownTargetDuringInitialization = &unknownTarget;
  const bool targetInitialized = compiler.createTarget();
  consumer.unknownTargetDuringInitialization = nullptr;
  if (replay) {
    auto &targetEvidence = replay->settings.target;
    using Initialization = ReplayTargetInitialization;
    targetEvidence.initialization =
        targetInitialized ? Initialization::Initialized
        : unknownTarget   ? Initialization::ClangUnknownTriple
                          : Initialization::FailedUnclassified;
    if (targetInitialized)
      targetEvidence.actualTriple = compiler.getTarget().getTriple().str();
  }
  if (restricted && !targetInitialized) {
    restricted->state = Restricted::TargetInitializationFailed;
    return {};
  }
  if (targetInitialized) {
    compiler.createFileManager(fs);
    if (replay) {
      const auto &boundVfs = compiler.getFileManager().getVirtualFileSystem();
      ReplayVfsSettings vfs{ReplayVfsBinding::Unconfirmed, {}};
      if (&boundVfs == fs.get()) {
        vfs.binding = ReplayVfsBinding::SnapshotInMemory;
        if (auto cwd = fs->getCurrentWorkingDirectory())
          vfs.workingDirectory = std::move(*cwd);
      }
      replay->settings.vfs = std::move(vfs);
    }
    compiler.createSourceManager(compiler.getFileManager());
    auto &sm = compiler.getSourceManager();
    auto main = compiler.getFileManager().getFileRef(
        profile.nativePath(profile.mainPath));
    if (!main) {
      llvm::consumeError(main.takeError());
      if (restricted) {
        restricted->state = Restricted::InvalidSnapshot;
        return {};
      }
      throw std::runtime_error("missing virtual main file");
    }
    sm.setMainFileID(sm.createFileID(*main, SourceLocation(), SrcMgr::C_User));
    if (restricted) {
      bool invalidBuffer = false;
      const auto bytes = sm.getBufferData(sm.getMainFileID(), &invalidBuffer);
      if (invalidBuffer || bytes != output->source.bytes()) {
        restricted->state = Restricted::MainBytesMismatch;
        return {};
      }
    }
    compiler.createPreprocessor(TU_Complete);
    auto &pp = compiler.getPreprocessor();
    if (restricted)
      pp.setPragmasEnabled(false);
    pp.addPPCallbacks(std::make_unique<TraceCallbacks>(pp, events, conditions));
    if (output)
      definitionMacros.registerWith(pp);
    if (replay) {
      replay->settings.preprocessor = describeReplayPreprocessor(pp);
      registerReplayCallbacks(
          pp, *replay, restricted ? &restricted->includeEvidence : nullptr);
    }
    compiler.createASTContext();
    compiler.setASTConsumer(std::make_unique<ASTConsumer>());
    compiler.createSema(TU_Complete, nullptr);
    if (replay)
      replay->settings.externalSources = ReplayExternalSources{
          compiler.getASTContext().getExternalSource() != nullptr,
          compiler.getSema().getExternalSource() != nullptr,
          pp.getExternalSource() != nullptr};
    if (restricted &&
        !restrictedSettingsMatch(replay->settings, pp, virtualCwd)) {
      restricted->state = Restricted::EffectiveSettingsMismatch;
      return {};
    }
    auto *conditional = output ? output->conditional : nullptr;
    if (conditional)
      registerConditionalCallbacks(pp, *conditional);
    // ParseAST enters/consumes the main file. Do not run a separate lexer pass.
    ParseAST(compiler.getSema());
    pp.EndSourceFile();
    const bool frontendError = compiler.getDiagnostics().hasErrorOccurred();
    if (conditional && conditional->run == ConditionalRun::Prefix &&
        !frontendError)
      conditional->run = ConditionalRun::Completed;
    if (replay)
      replay->run = frontendError ? ReplayRun::EndedWithError
                                  : ReplayRun::EndedWithoutError;
    if (restricted) {
      // This is an observation of the protected trial. If a pragma could have
      // affected the ordinary run, never reinterpret this AST or its errors as
      // evidence of the ordinary run's meaning.
      if (!replay->pragmaStarts.empty()) {
        restricted->state = Restricted::PragmaStarted;
        return {};
      }
      restricted->state = frontendError ? Restricted::FrontendError
                                        : Restricted::CompletedForEvidence;
    }
    if (!frontendError) {
      if (replay)
        collectReplaySourceLocationExpressions(compiler.getASTContext(),
                                               replay->sourceLocation);
      if (output && output->complexity) {
        collectComplexity(compiler.getASTContext(), std::move(conditions),
                          astDiagnostics, functions, definitionMacros,
                          output->source, *output->complexity);
      } else {
        functions = collectAstEvidence(compiler.getASTContext(),
                                       std::move(conditions), astDiagnostics);
        if (output && output->correspondence)
          *output->correspondence =
              definitionMacros.match(compiler.getASTContext(), output->source);
      }
    }
  }
  if (restricted)
    return {};
  const char *ppStatus = diagnostics.empty() ? "complete" : "partial";
  const char *status =
      diagnostics.empty() && astDiagnostics.empty() ? "complete" : "partial";
  Object ast{{"status", status},
             {"functions", std::move(functions)},
             {"diagnostics", std::move(astDiagnostics)}};
  return Object{{"target", profile.target},
                {"status", status},
                {"pp_status", ppStatus},
                {"events", std::move(events)},
                {"diagnostics", std::move(diagnostics)},
                {"ast", std::move(ast)}};
}

llvm::json::Object
traceWithComplexity(const BuildProfile &profile, const IndexedMain &source,
                    ProfileComplexity &complexity,
                    ProfileReplayEvidence *replay,
                    RestrictedProfileResult *restricted = nullptr,
                    ProfileConditionalEvidence *conditional = nullptr) {
  complexity = {};
  if (conditional)
    *conditional = {};
  if (replay)
    *replay = {};
  for (const auto &function : source.index().functions)
    complexity.source.push_back({function.complexity, std::nullopt, {}});
  InternalOutput output{source, nullptr, &complexity, conditional};
  auto trace = traceProfileImpl(profile, &output, replay, restricted);
  for (auto &row : complexity.source) {
    const auto *match =
        row.effectiveIndex ? &complexity.effective[*row.effectiveIndex].evidence
                           : nullptr;
    row.difference = compareComplexity(
        complexity.astObserved, complexity.correspondenceObserved,
        row.source.value, BranchComplexity::formula, match,
        FunctionEvaluation::formula);
  }
  return trace;
}

} // namespace

llvm::json::Object traceProfile(const BuildProfile &profile) {
  return traceProfileImpl(profile, nullptr);
}

llvm::json::Object traceProfile(const BuildProfile &profile,
                                const IndexedMain &source,
                                ProfileCorrespondence &correspondence) {
  correspondence = {};
  InternalOutput output{source, &correspondence};
  return traceProfileImpl(profile, &output);
}

llvm::json::Object traceProfile(const BuildProfile &profile,
                                const IndexedMain &source,
                                ProfileComplexity &complexity) {
  return traceWithComplexity(profile, source, complexity, nullptr);
}

llvm::json::Object traceProfile(const BuildProfile &profile,
                                const IndexedMain &source,
                                ProfileComplexity &complexity,
                                ProfileConditionalEvidence &conditional) {
  return traceWithComplexity(profile, source, complexity, nullptr, nullptr,
                             &conditional);
}

llvm::json::Object traceProfile(const BuildProfile &profile,
                                const IndexedMain &source,
                                ProfileComplexity &complexity,
                                ProfileReplayEvidence &replay) {
  return traceWithComplexity(profile, source, complexity, &replay);
}

llvm::json::Object traceProfile(const BuildProfile &profile,
                                ProfileReplayEvidence &replay) {
  replay = {};
  return traceProfileImpl(profile, nullptr, &replay);
}

RestrictedProfileResult runRestrictedProfile(const BuildProfile &profile,
                                             const IndexedMain &main) {
  RestrictedProfileResult result;
  traceWithComplexity(profile, main, result.complexity, &result.replay,
                      &result);
  return result;
}

} // namespace lcm
