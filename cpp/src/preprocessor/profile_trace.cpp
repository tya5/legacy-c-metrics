#include "preprocessor/profile_trace.h"

#include "effective_ast/evidence.h"
#include "function_correspondence/profile_evidence.h"
#include "preprocessor/profile_location.h"

#include "clang/AST/ASTConsumer.h"

#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/DiagnosticLex.h"
#include "clang/Basic/FileManager.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Basic/TargetInfo.h"
#include "clang/Basic/TargetOptions.h"
#include "clang/Frontend/CompilerInstance.h"
#include "clang/Frontend/CompilerInvocation.h"
#include "clang/Lex/HeaderSearchOptions.h"
#include "clang/Lex/Lexer.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Preprocessor.h"
#include "clang/Lex/PreprocessorOptions.h"
#include "clang/Parse/ParseAST.h"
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

  void HandleDiagnostic(DiagnosticsEngine::Level level,
                        const Diagnostic &info) override {
    DiagnosticConsumer::HandleDiagnostic(level, info);
    if (level < DiagnosticsEngine::Error)
      return;
    llvm::SmallString<128> message;
    info.FormatDiagnostic(message);
    const auto id = info.getID();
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

struct CorrespondenceOutput {
  const IndexedMain &source;
  ProfileCorrespondence &result;
};

llvm::json::Object traceProfileImpl(const BuildProfile &profile,
                                    CorrespondenceOutput *output) {
  Array events, diagnostics, astDiagnostics, functions;
  ConditionalRanges conditions;
  DefinitionMacroEvidence definitionMacros;
  TraceDiagnostics consumer(diagnostics, astDiagnostics);
  CompilerInstance compiler;
  auto invocation = std::make_shared<CompilerInvocation>();
  invocation->getTargetOpts().Triple = profile.target;
  llvm::Triple target(profile.target);
  std::vector<std::string> includes;
  LangOptions::setLangDefaults(invocation->getLangOpts(), Language::C, target,
                               includes, LangStandard::lang_gnu17);
  auto &headerSearch = invocation->getHeaderSearchOpts();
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

  auto fs = llvm::makeIntrusiveRefCnt<llvm::vfs::InMemoryFileSystem>();
  for (const auto &file : profile.files)
    if (!fs->addFile(profile.nativePath(file.path), 0,
                     llvm::MemoryBuffer::getMemBufferCopy(file.content)))
      throw std::runtime_error("could not populate virtual file snapshot");
  if (fs->setCurrentWorkingDirectory(profile.nativePath(".")))
    throw std::runtime_error("invalid virtual working directory");
  compiler.setInvocation(std::move(invocation));
  compiler.createDiagnostics(&consumer, false);
  if (compiler.createTarget()) {
    compiler.createFileManager(fs);
    compiler.createSourceManager(compiler.getFileManager());
    auto &sm = compiler.getSourceManager();
    auto main = compiler.getFileManager().getFileRef(
        profile.nativePath(profile.mainPath));
    if (!main) {
      llvm::consumeError(main.takeError());
      throw std::runtime_error("missing virtual main file");
    }
    sm.setMainFileID(sm.createFileID(*main, SourceLocation(), SrcMgr::C_User));
    compiler.createPreprocessor(TU_Complete);
    auto &pp = compiler.getPreprocessor();
    pp.addPPCallbacks(std::make_unique<TraceCallbacks>(pp, events, conditions));
    if (output)
      definitionMacros.registerWith(pp);
    compiler.createASTContext();
    compiler.setASTConsumer(std::make_unique<ASTConsumer>());
    compiler.createSema(TU_Complete, nullptr);
    // ParseAST enters/consumes the main file. Do not run a separate lexer pass.
    ParseAST(compiler.getSema());
    pp.EndSourceFile();
    if (!compiler.getDiagnostics().hasErrorOccurred()) {
      functions = collectAstEvidence(compiler.getASTContext(),
                                     std::move(conditions), astDiagnostics);
      if (output)
        output->result =
            definitionMacros.match(compiler.getASTContext(), output->source);
    }
  }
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

} // namespace

llvm::json::Object traceProfile(const BuildProfile &profile) {
  return traceProfileImpl(profile, nullptr);
}

llvm::json::Object traceProfile(const BuildProfile &profile,
                                const IndexedMain &source,
                                ProfileCorrespondence &correspondence) {
  correspondence = {};
  CorrespondenceOutput output{source, correspondence};
  return traceProfileImpl(profile, &output);
}

} // namespace lcm
