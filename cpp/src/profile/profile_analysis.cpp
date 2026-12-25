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
#include "clang/Lex/HeaderSearch.h"
#include "clang/Lex/Lexer.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Preprocessor.h"
#include "clang/Parse/ParseAST.h"
#include "llvm/ADT/DenseMap.h"
#include "llvm/ADT/DenseSet.h"
#include "llvm/ADT/STLExtras.h"
#include "llvm/ADT/StringExtras.h"
#include "llvm/Support/FileSystem.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/Path.h"
#include "llvm/Support/SHA256.h"
#include "llvm/Support/VirtualFileSystem.h"

#include <algorithm>
#include <map>
#include <memory>
#include <set>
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

// Conditional groups and the arms this profile skipped, per file inclusion.
struct Conditionals {
  FileConditions groups;
  std::map<FileID, std::vector<Interval>> skipped;
};

class ConditionalCallbacks final : public PPCallbacks {
public:
  ConditionalCallbacks(const SourceManager &sm, Conditionals &out)
      : sm(sm), out(out) {}

  void Endif(SourceLocation end, SourceLocation start) override {
    if (const auto id = sameFile(start, end))
      out.groups[*id].emplace_back(sm.getFileOffset(start),
                                   sm.getFileOffset(end));
  }

  void SourceRangeSkipped(clang::SourceRange range, SourceLocation) override {
    if (const auto id = sameFile(range.getBegin(), range.getEnd()))
      out.skipped[*id].emplace_back(sm.getFileOffset(range.getBegin()),
                                    sm.getFileOffset(range.getEnd()));
  }

private:
  std::optional<FileID> sameFile(SourceLocation a, SourceLocation b) const {
    if (a.isInvalid() || b.isInvalid() || !a.isFileID() || !b.isFileID())
      return std::nullopt;
    const auto id = sm.getFileID(a);
    if (id != sm.getFileID(b))
      return std::nullopt;
    return id;
  }

  const SourceManager &sm;
  Conditionals &out;
};

// ADR-002: the include guard Clang recognized for the file (its controlling
// macro) is not a conditional arm for activation. Clang recognizes one only
// when the guard's `#ifndef`/`#if !defined` is the file's first token and its
// `#endif` the last, so it is the group that opens first.
ConditionalRanges withoutIncludeGuard(const SourceManager &sm,
                                      const HeaderSearch &headers, FileID id,
                                      ConditionalRanges ranges) {
  const auto file = sm.getFileEntryRefForID(id);
  const auto *info = file ? headers.getExistingFileInfo(*file) : nullptr;
  if (!info || !info->ControllingMacro)
    return ranges;
  const auto guard = std::min_element(ranges.begin(), ranges.end());
  if (guard != ranges.end())
    ranges.erase(guard);
  return ranges;
}

// Every inclusion of each file the preprocessor entered, in order.
using Inclusions = std::map<const FileEntry *, std::vector<FileID>>;

class InclusionCallbacks final : public PPCallbacks {
public:
  InclusionCallbacks(const SourceManager &sm, Inclusions &out)
      : sm(sm), out(out) {}

  void LexedFileChanged(FileID id, LexedFileChangeReason reason,
                        SrcMgr::CharacteristicKind, FileID,
                        SourceLocation) override {
    if (reason != LexedFileChangeReason::EnterFile)
      return;
    if (const auto file = sm.getFileEntryRefForID(id))
      out[&file->getFileEntry()].push_back(id);
  }

private:
  const SourceManager &sm;
  Inclusions &out;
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

// M_UNRESOLVED_EXPANSION_COUNT per file inclusion. An expansion belongs to
// the inclusion being lexed when it happens (expansions nested in other
// expansions included), independent of the range being checked.
using Expansions = std::map<FileID, int64_t>;

// ADR-026: one macro expansion: the invocation's name token (also where its
// expansion starts), the definition's name token, and whether its range maps
// back to one file.
struct ExpansionRecord {
  SourceLocation name;
  SourceLocation definition;
  bool unresolved;
};

class ExpansionCallbacks final : public PPCallbacks {
public:
  ExpansionCallbacks(const Preprocessor &pp, Expansions &unresolved,
                     std::vector<ExpansionRecord> &records)
      : pp(pp), unresolved(unresolved), records(records) {}

  // Also called for expansions in #if/#elif expressions; `defined`, #ifdef,
  // #ifndef and #undef do not expand.
  void MacroExpands(const Token &name, const MacroDefinition &definition,
                    clang::SourceRange range, const MacroArgs *) override {
    const auto *lexer = pp.getCurrentFileLexer();
    const auto &sm = pp.getSourceManager();
    const auto begin = range.getBegin();
    const auto end = range.getEnd();
    const bool unmapped =
        !fileLocation(sm, begin) || !fileLocation(sm, end) ||
        sm.getFileID(sm.getFileLoc(begin)) != sm.getFileID(sm.getFileLoc(end));
    if (lexer && unmapped)
      ++unresolved[lexer->getFileID()];
    if (const auto *info = definition.getMacroInfo())
      records.push_back(
          {name.getLocation(), info->getDefinitionLoc(), unmapped});
  }

private:
  const Preprocessor &pp;
  Expansions &unresolved;
  std::vector<ExpansionRecord> &records;
};

// ADR-027 PP_UNDEFINED_MACRO_COUNT: per file inclusion, the identifiers
// written in an evaluated #if/#elif expression that were no macro when it was
// evaluated (C17 6.10.1p4 evaluates them as 0).
using UndefinedMacros = std::map<FileID, std::set<std::string>>;

class UndefinedCallbacks final : public PPCallbacks {
public:
  UndefinedCallbacks(const Preprocessor &pp, UndefinedMacros &out)
      : pp(pp), out(out) {}

  void If(SourceLocation, clang::SourceRange condition,
          ConditionValueKind value) override {
    if (value != CVK_NotEvaluated)
      collect(condition.getBegin());
  }

  void Elif(SourceLocation, clang::SourceRange condition,
            ConditionValueKind value, SourceLocation) override {
    if (value != CVK_NotEvaluated)
      collect(condition.getBegin());
  }

private:
  // The expression's written tokens up to the end of the directive. Not
  // counted: `defined` and its operand, the `__has_*` operators and their
  // operands, and the arguments of a macro invocation (what a macro produces
  // cannot be told apart from a function name, ADR-027).
  void collect(SourceLocation begin) {
    const auto &sm = pp.getSourceManager();
    // The range starts at the first token after expansion: a macro's
    // expansion starts where its name is written.
    begin = sm.getExpansionLoc(begin);
    if (begin.isInvalid() || !begin.isFileID())
      return;
    const auto [id, offset] = sm.getDecomposedLoc(begin);
    bool invalid = false;
    const auto buffer = sm.getBufferData(id, &invalid);
    if (invalid)
      return;
    Lexer lexer(sm.getLocForStartOfFile(id), pp.getLangOpts(), buffer.begin(),
                buffer.begin() + offset, buffer.end());
    lexer.setParsingPreprocessorDirective(true);
    std::vector<Token> tokens;
    for (Token token; lexer.LexFromRawLexer(token),
                      !token.is(tok::eod) && !token.is(tok::eof);)
      tokens.push_back(token);
    auto &names = out[id];
    const auto skipParenthesized = [&](std::size_t &i) {
      if (i + 1 >= tokens.size() || !tokens[i + 1].is(tok::l_paren))
        return;
      int depth = 0;
      for (++i; i < tokens.size(); ++i) {
        depth += tokens[i].is(tok::l_paren);
        depth -= tokens[i].is(tok::r_paren);
        if (depth == 0)
          return;
      }
    };
    for (std::size_t i = 0; i < tokens.size(); ++i) {
      if (!tokens[i].is(tok::raw_identifier))
        continue;
      const auto name = tokens[i].getRawIdentifier();
      if (name == "defined") {
        if (i + 1 < tokens.size() && tokens[i + 1].is(tok::l_paren))
          skipParenthesized(i);
        else
          ++i;
        continue;
      }
      if (name.starts_with("__has_")) {
        skipParenthesized(i);
        continue;
      }
      const auto *info = pp.getMacroInfo(pp.getIdentifierInfo(name));
      if (!info) {
        names.insert(name.str());
        continue;
      }
      if (info->isFunctionLike() || info->isBuiltinMacro())
        skipParenthesized(i);
    }
  }

  const Preprocessor &pp;
  UndefinedMacros &out;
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

std::string sha256Hex(llvm::StringRef data) {
  return llvm::toHex(llvm::SHA256::hash(llvm::arrayRefFromStringRef(data)),
                     /*LowerCase=*/true);
}

std::vector<ProfileDependency> dependencies(const SourceManager &sm) {
  std::map<std::string, std::string> read;
  for (auto it = sm.fileinfo_begin(); it != sm.fileinfo_end(); ++it) {
    const auto data = it->second->getBufferDataIfLoaded();
    if (!data)
      continue;
    read.emplace(absolutePath(sm.getFileManager(), it->first.getName()),
                 sha256Hex(*data));
  }
  std::vector<ProfileDependency> result;
  for (auto &[path, hash] : read)
    result.push_back({path, hash});
  return result;
}

// Is `path` below the directory `root`? Directories are compared by identity,
// not by spelling (symlinks, Windows path forms).
bool under(const llvm::sys::fs::UniqueID &root, llvm::StringRef path) {
  for (auto parent = llvm::sys::path::parent_path(path); !parent.empty();) {
    llvm::sys::fs::UniqueID id;
    if (!llvm::sys::fs::getUniqueID(parent, id) && id == root)
      return true;
    const auto next = llvm::sys::path::parent_path(parent);
    if (next == parent)
      break;
    parent = next;
  }
  return false;
}

std::string realPath(llvm::StringRef path) {
  llvm::SmallString<256> real;
  if (llvm::sys::fs::real_path(path, real))
    throw std::runtime_error("cannot resolve the path of a read file");
  llvm::sys::path::native(real);
  return real.str().str();
}

// A file the translation unit read under the root, other than its main file
// (ADR-024).
struct ReadHeader {
  std::string sha256;
  llvm::StringRef bytes;
  const FileEntry *file;
};

std::map<std::string, ReadHeader>
readHeaders(const SourceManager &sm, const llvm::sys::fs::UniqueID &root,
            const FileEntry &main) {
  std::map<std::string, ReadHeader> headers;
  for (auto it = sm.fileinfo_begin(); it != sm.fileinfo_end(); ++it) {
    const auto &file = it->first.getFileEntry();
    const auto data = it->second->getBufferDataIfLoaded();
    if (&file == &main || !data)
      continue;
    auto path =
        realPath(absolutePath(sm.getFileManager(), it->first.getName()));
    if (under(root, path))
      headers.try_emplace(std::move(path),
                          ReadHeader{sha256Hex(*data), *data, &file});
  }
  return headers;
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

// The location of `loc` in one of the file's inclusions, following includes
// back to it.
std::optional<unsigned> fileOffset(const SourceManager &sm,
                                   llvm::ArrayRef<FileID> inclusions,
                                   SourceLocation loc) {
  loc = sm.getExpansionLoc(loc);
  while (loc.isValid() && !llvm::is_contained(inclusions, sm.getFileID(loc)))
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

SourceRange fileRange(const SourceManager &sm, const LangOptions &lang,
                      llvm::StringRef bytes, llvm::ArrayRef<FileID> inclusions,
                      const FunctionDecl &fn) {
  const auto begin = fileOffset(sm, inclusions, fn.getBeginLoc());
  // The last character of the outermost expansion: a definition generated by
  // a macro ends at the invocation's closing parenthesis.
  const auto endLoc = sm.getExpansionRange(fn.getEndLoc()).getEnd();
  auto end = fileOffset(sm, inclusions, endLoc);
  if (!begin || !end)
    throw std::logic_error("definition without a range in its file");
  if (llvm::is_contained(inclusions, sm.getFileID(endLoc)))
    if (const auto length = Lexer::MeasureTokenLength(endLoc, sm, lang))
      *end += length - 1;
  return {position(bytes, *begin), position(bytes, *end)};
}

bool skipped(const std::vector<Interval> &ranges, std::size_t offset) {
  return std::any_of(ranges.begin(), ranges.end(), [&](const Interval &r) {
    return r.first <= offset && offset < r.second;
  });
}

bool skippedEverywhere(const Conditionals &conditionals,
                       llvm::ArrayRef<FileID> inclusions, std::size_t offset) {
  return std::all_of(inclusions.begin(), inclusions.end(), [&](FileID id) {
    const auto ranges = conditionals.skipped.find(id);
    return ranges != conditionals.skipped.end() &&
           skipped(ranges->second, offset);
  });
}

std::vector<MacroContribution> contributions(const FunctionEvidence &fn) {
  std::vector<MacroContribution> result;
  for (const auto &[key, points] : fn.macros)
    result.push_back(
        {key.first, key.second, points.resolved, points.unresolved});
  return result;
}

// ADR-026: the macro definitions of the analyzed files, by their S indexes.
class AnalyzedMacros {
public:
  AnalyzedMacros(const SourceManager &sm,
                 const llvm::DenseMap<FileID, unsigned> &files,
                 const std::vector<const IndexedMain *> &indexes)
      : sm(sm), files(files), indexes(indexes) {}

  // The definition whose name token is at `loc` (Clang's definition location).
  std::optional<MacroKey> named(SourceLocation loc) const {
    const auto at = located(loc);
    if (!at)
      return std::nullopt;
    const auto &macros = indexes[at->first]->index().macros;
    const auto found =
        std::lower_bound(macros.begin(), macros.end(), at->second,
                         [](const SourceMacro &m, unsigned offset) {
                           return m.nameOffset < offset;
                         });
    if (found == macros.end() || found->nameOffset != at->second)
      return std::nullopt;
    return MacroKey{at->first, static_cast<unsigned>(found - macros.begin())};
  }

  // The definition whose replacement list holds the spelling location `loc`.
  std::optional<MacroKey> body(SourceLocation loc) const {
    const auto at = located(loc);
    if (!at)
      return std::nullopt;
    const auto &macros = indexes[at->first]->index().macros;
    const auto next =
        std::upper_bound(macros.begin(), macros.end(), at->second,
                         [](unsigned offset, const SourceMacro &m) {
                           return offset < m.bodyBegin;
                         });
    if (next == macros.begin())
      return std::nullopt;
    const auto &candidate = *std::prev(next);
    if (at->second >= candidate.bodyEnd)
      return std::nullopt;
    return MacroKey{at->first,
                    static_cast<unsigned>(std::prev(next) - macros.begin())};
  }

  // The definition of the innermost macro expansion that produced `loc`: an
  // argument's expansion belongs to the macro whose body took the argument.
  std::optional<MacroKey> innermost(SourceLocation loc) const {
    while (loc.isMacroID() && sm.isMacroArgExpansion(loc))
      loc = sm.getImmediateExpansionRange(loc).getBegin();
    if (!loc.isMacroID())
      return std::nullopt;
    const auto start = sm.getSLocEntry(sm.getFileID(loc))
                           .getExpansion()
                           .getExpansionLocStart();
    const auto found = expansionDefinitions.find(start);
    if (found == expansionDefinitions.end())
      return std::nullopt;
    return named(found->second);
  }

  // Each analyzed file's definitions as this unit used them.
  std::vector<MacroUses>
  uses(const std::vector<ExpansionRecord> &records,
       const Conditionals &conditionals,
       const std::vector<const std::vector<FileID> *> &inclusions) const {
    std::vector<MacroUses> result(indexes.size());
    for (unsigned file = 0; file < indexes.size(); ++file) {
      const auto &macros = indexes[file]->index().macros;
      for (unsigned definition = 0; definition < macros.size(); ++definition)
        if (skippedEverywhere(conditionals, *inclusions[file],
                              macros[definition].nameOffset))
          result[file].skipped.push_back(definition);
    }
    for (const auto &record : records) {
      const auto key = named(record.definition);
      // Counted where the invocation's name is written in an analyzed file.
      const auto at = located(sm.getSpellingLoc(record.name));
      if (!key || !at)
        continue;
      auto &uses = result[key->first];
      uses.references.push_back({key->second, *at});
      if (record.unresolved)
        uses.unresolvedExpansions.push_back({key->second, *at});
    }
    for (auto &uses : result)
      for (auto *references : {&uses.references, &uses.unresolvedExpansions}) {
        llvm::sort(*references);
        references->erase(std::unique(references->begin(), references->end()),
                          references->end());
      }
    return result;
  }

  // Every expansion's start, before `innermost` is asked.
  void record(const std::vector<ExpansionRecord> &records) {
    for (const auto &record : records)
      expansionDefinitions.try_emplace(record.name, record.definition);
  }

private:
  std::optional<MacroPosition> located(SourceLocation loc) const {
    if (loc.isInvalid() || !loc.isFileID())
      return std::nullopt;
    const auto [id, offset] = sm.getDecomposedLoc(loc);
    const auto file = files.find(id);
    if (file == files.end())
      return std::nullopt;
    return MacroPosition{file->second, offset};
  }

  const SourceManager &sm;
  const llvm::DenseMap<FileID, unsigned> &files;
  const std::vector<const IndexedMain *> &indexes;
  llvm::DenseMap<SourceLocation, SourceLocation> expansionDefinitions;
};

// What one translation unit observed: the AST evidence of every analyzed
// file and the preprocessing of each inclusion.
struct Observed {
  ASTContext &ctx;
  const AstEvidence &evidence;
  const Conditionals &conditionals;
  const Expansions &expansions;
  const UndefinedMacros &undefined;
};

// The E of the functions written in one analyzed file, whose inclusions in
// the translation unit are `inclusions` (none: the unit read the file but did
// not enter it, so none of its functions is compiled).
FileEffects fileEffects(const Observed &observed, const IndexedMain &file,
                        llvm::ArrayRef<FileID> inclusions) {
  const auto &sm = observed.ctx.getSourceManager();
  const auto &functions = file.index().functions;
  const auto &evidence = observed.evidence;
  FileEffects result;
  int64_t unresolved = 0;
  for (const auto id : inclusions)
    if (const auto found = observed.expansions.find(id);
        found != observed.expansions.end())
      unresolved += found->second;
  result.unresolvedExpansions = unresolved;
  // ADR-027: an arm is selected in an inclusion when its lines are not in a
  // range the preprocessor skipped there; arms in a skipped arm are skipped.
  std::vector<unsigned> selected;
  const auto &arms = file.index().arms;
  for (unsigned arm = 0; arm < arms.size(); ++arm)
    if (!inclusions.empty() &&
        !skippedEverywhere(observed.conditionals, inclusions, arms[arm].body))
      selected.push_back(arm);
  result.selectedArms = std::move(selected);
  std::set<std::string> undefined;
  for (const auto id : inclusions)
    if (const auto found = observed.undefined.find(id);
        found != observed.undefined.end())
      undefined.insert(found->second.begin(), found->second.end());
  result.undefinedMacros.emplace(undefined.begin(), undefined.end());

  llvm::DenseMap<const FunctionDecl *, std::size_t> evidenceIndex;
  std::vector<std::size_t> own;
  for (std::size_t i = 0; i < evidence.functions.size(); ++i) {
    const auto at =
        sm.getExpansionLoc(evidence.functions[i].definition->getLocation());
    if (llvm::is_contained(inclusions, sm.getFileID(at))) {
      evidenceIndex.try_emplace(evidence.functions[i].definition, i);
      own.push_back(i);
    }
  }
  llvm::DenseMap<std::size_t, std::size_t> candidates;
  llvm::DenseMap<std::size_t, std::size_t> definitionOf;
  const auto matching = matchDefinitions(
      observed.ctx, file, inclusions,
      [&](const FunctionDecl &fn, std::size_t candidate) {
        const auto found = evidenceIndex.find(&fn);
        if (found != evidenceIndex.end()) {
          candidates.try_emplace(candidate, found->second);
          definitionOf.try_emplace(found->second, candidate);
        }
      });
  if (!inclusions.empty() && !matching.astObserved)
    throw std::logic_error("definition evidence missing after a clean parse");

  result.source.assign(functions.size(),
                       {EffectiveUnavailable::UnmatchedFunction, std::nullopt});
  llvm::DenseSet<std::size_t> paired;
  for (const auto &pair : matching.pairs) {
    const auto found = candidates.find(pair.effectiveIndex);
    if (found == candidates.end())
      throw std::logic_error("paired definition without E evidence");
    const auto &fn = evidence.functions[found->second];
    result.source[pair.sourceIndex] = {effectiveValue(fn.complexity),
                                       fn.definition->getNameAsString(),
                                       contributions(fn)};
    paired.insert(found->second);
  }
  // ADR-016: an unmatched S function in an arm this profile skipped (in every
  // inclusion of the file) does not exist in this profile.
  for (std::size_t i = 0; i < functions.size(); ++i)
    if (std::holds_alternative<EffectiveUnavailable>(result.source[i].value) &&
        std::get<EffectiveUnavailable>(result.source[i].value) ==
            EffectiveUnavailable::UnmatchedFunction &&
        skippedEverywhere(observed.conditionals, inclusions,
                          functions[i].anchors.declaration))
      result.source[i].value = EffectiveUnavailable::NotApplicable;
  for (const auto i : own) {
    if (paired.contains(i))
      continue;
    const auto &fn = *evidence.functions[i].definition;
    const auto definition = definitionOf.find(i);
    if (definition == definitionOf.end())
      throw std::logic_error("E definition without correspondence evidence");
    std::optional<WrittenBraces> written;
    if (const auto &braces = matching.definitions[definition->second].braces) {
      const auto at = [&](std::size_t offset) {
        return position(file.bytes(), static_cast<unsigned>(offset));
      };
      written = WrittenBraces{at(braces->open), at(braces->close)};
    }
    result.effectiveOnly.push_back(
        {fn.getNameAsString(),
         fileRange(sm, observed.ctx.getLangOpts(), file.bytes(), inclusions,
                   fn),
         written, effectiveValue(evidence.functions[i].complexity),
         contributions(evidence.functions[i])});
  }
  return result;
}

} // namespace

bool ProfileAnalysis::complete() const {
  return std::none_of(diagnostics.begin(), diagnostics.end(),
                      [](const auto &d) { return d.error; });
}

ProfileAnalysis analyzeProfile(const ProfileInput &input,
                               const IndexedMain &main) {
  ProfileAnalysis result;
  llvm::sys::fs::UniqueID root;
  if (llvm::sys::fs::getUniqueID(input.root, root))
    throw std::runtime_error("cannot identify the root directory");
  std::map<std::string, ReadHeader> headers;
  // An error withholds E for the whole translation unit: of the main file and
  // of every header it read.
  const auto withhold = [&](EffectiveUnavailable reason) {
    result.source.assign(main.index().functions.size(), {reason, std::nullopt});
    for (const auto &[path, header] : headers) {
      const IndexedMain indexed(header.bytes.str());
      FileEffects effects;
      effects.source.assign(indexed.index().functions.size(),
                            {reason, std::nullopt});
      result.headers.push_back({path, header.sha256, std::move(effects)});
    }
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
  Conditionals conditionals;
  pp.addPPCallbacks(std::make_unique<ConditionalCallbacks>(sm, conditionals));
  Inclusions inclusions;
  pp.addPPCallbacks(std::make_unique<InclusionCallbacks>(sm, inclusions));
  Expansions expansions;
  std::vector<ExpansionRecord> expansionRecords;
  pp.addPPCallbacks(
      std::make_unique<ExpansionCallbacks>(pp, expansions, expansionRecords));
  UndefinedMacros undefined;
  pp.addPPCallbacks(std::make_unique<UndefinedCallbacks>(pp, undefined));
  compiler.createASTContext();
  compiler.setASTConsumer(std::make_unique<ASTConsumer>());
  compiler.createSema(TU_Complete, nullptr);
  ParseAST(compiler.getSema());
  pp.EndSourceFile();
  result.dependencies = dependencies(sm);
  headers = readHeaders(sm, root, entry->getFileEntry());
  if (compiler.getDiagnostics().hasErrorOccurred())
    return withhold(consumer.missingHeader
                        ? EffectiveUnavailable::MissingHeader
                        : EffectiveUnavailable::FrontendError);

  // The analyzed files: the main file and the headers (ADR-024).
  const auto mainInclusions = std::vector<FileID>{sm.getMainFileID()};
  std::vector<const std::vector<FileID> *> analyzed{&mainInclusions};
  const std::vector<FileID> notEntered;
  for (const auto &[path, header] : headers) {
    const auto found = inclusions.find(header.file);
    analyzed.push_back(found == inclusions.end() ? &notEntered
                                                 : &found->second);
  }
  // Each inclusion's analyzed file: 0 the main file, i + 1 the i-th header.
  llvm::DenseMap<FileID, unsigned> analyzedIds;
  for (unsigned file = 0; file < analyzed.size(); ++file)
    for (const auto id : *analyzed[file])
      analyzedIds.try_emplace(id, file);
  const auto isAnalyzed = [&](FileID id) { return analyzedIds.contains(id); };
  std::vector<const IndexedMain *> indexes{&main};
  std::vector<std::unique_ptr<IndexedMain>> headerIndexes;
  for (const auto &[path, header] : headers) {
    headerIndexes.push_back(std::make_unique<IndexedMain>(header.bytes.str()));
    indexes.push_back(headerIndexes.back().get());
  }
  AnalyzedMacros macros(sm, analyzedIds, indexes);
  macros.record(expansionRecords);
  FileConditions groups;
  for (auto &[id, ranges] : conditionals.groups)
    if (isAnalyzed(id))
      groups.emplace(id, withoutIncludeGuard(sm, pp.getHeaderSearchInfo(), id,
                                             std::move(ranges)));
  auto &ctx = compiler.getASTContext();
  const auto atBody = [&](SourceLocation loc) { return macros.body(loc); };
  const auto atInnermost = [&](SourceLocation loc) {
    return macros.innermost(loc);
  };
  const auto evidence = collectAstEvidence(ctx, isAnalyzed, std::move(groups),
                                           {atBody, atInnermost});
  for (const auto loc : evidence.unresolved) {
    ProfileDiagnostic diagnostic{
        ProfileDiagnosticCode::UnresolvedOrigin, false,
        "Clang did not establish the spelling origin of this point",
        std::nullopt, std::nullopt};
    locate(sm, loc, diagnostic);
    result.diagnostics.push_back(std::move(diagnostic));
  }
  auto uses = macros.uses(expansionRecords, conditionals, analyzed);
  const Observed observed{ctx, evidence, conditionals, expansions, undefined};
  static_cast<FileEffects &>(result) =
      fileEffects(observed, main, mainInclusions);
  result.macros = std::move(uses[0]);
  std::size_t next = 1;
  for (const auto &[path, header] : headers) {
    result.headers.push_back(
        {path, header.sha256,
         fileEffects(observed, *indexes[next], *analyzed[next])});
    result.headers.back().effects.macros = std::move(uses[next]);
    ++next;
  }
  return result;
}

} // namespace lcm
