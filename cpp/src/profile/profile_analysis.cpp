#include "profile/profile_analysis.h"

#include "effective_ast/evidence.h"
#include "effective_ast/interrupts.h"
#include "function_correspondence/profile_evidence.h"
#include "profile/builtin_headers.h"
#include "profile/compile_invocation.h"
#include "profile/compiled_text.h"

#include "clang/AST/ASTConsumer.h"
#include "clang/AST/ASTContext.h"
#include "clang/AST/Attr.h"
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
#include "clang/Lex/MacroArgs.h"
#include "clang/Lex/MacroInfo.h"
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
#include <functional>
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

// ADR-065: the `#` of the directive that entered each inclusion.
using IncludedAt = llvm::DenseMap<FileID, SourceLocation>;

// ADR-035: an #include/#include_next the preprocessor processed, whether it
// entered the file or not (an include guard skips it).
struct IncludeEvent {
  SourceLocation hash;
  // None when Clang did not find the file, which is an error.
  OptionalFileEntryRef file;
  // The name as written, with its delimiters.
  std::string written;
};

class InclusionCallbacks final : public PPCallbacks {
public:
  InclusionCallbacks(const SourceManager &sm, Inclusions &out,
                     std::vector<IncludeEvent> &includes, IncludedAt &entered)
      : sm(sm), out(out), includes(includes), entered(entered) {}

  void InclusionDirective(SourceLocation hash, const Token &, StringRef name,
                          bool angled, CharSourceRange,
                          OptionalFileEntryRef file, StringRef, StringRef,
                          const Module *, SrcMgr::CharacteristicKind) override {
    includes.push_back(
        {hash, file, (angled ? "<" + name + ">" : "\"" + name + "\"").str()});
    // The file it enters, if any, is the next one entered.
    pending = hash;
  }

  void LexedFileChanged(FileID id, LexedFileChangeReason reason,
                        SrcMgr::CharacteristicKind, FileID,
                        SourceLocation) override {
    if (reason != LexedFileChangeReason::EnterFile)
      return;
    if (pending.isValid())
      entered.try_emplace(id, pending);
    pending = SourceLocation();
    if (const auto file = sm.getFileEntryRefForID(id))
      out[&file->getFileEntry()].push_back(id);
  }

private:
  const SourceManager &sm;
  Inclusions &out;
  std::vector<IncludeEvent> &includes;
  IncludedAt &entered;
  SourceLocation pending;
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

// ADR-026/029: one macro expansion of the unit. Kept for the unit only: a
// definition keeps one (produced, written, depth) per source call position.
struct ExpansionRecord {
  // The invocation's name token, also where its expansion starts.
  SourceLocation name;
  // The definition's name token.
  SourceLocation definition;
  // Its range does not map back to one file.
  bool unresolved;
  // In an #if/#elif expression: not a source call of ADR-029.
  bool condition;
  // ADR-032: an argument for a multiply expanded parameter changes state.
  bool sideEffect;
  // The expansion during which it happened (index + 1), 0 at the top.
  unsigned parent;
  // 1 at the top, one more than its parent's.
  unsigned level;
  // The deepest level among it and the expansions during it.
  unsigned deepest;
  // The tokens written for the invocation: the name, and for a function-like
  // macro the parentheses, the arguments' tokens and the commas written.
  unsigned written;
  // The final tokens (those the parser receives) it produced.
  uint64_t produced;
};

// ADR-032: are the unexpanded tokens of one argument written with an
// assignment, a compound assignment, `++`, `--` or a call shape (an
// identifier, not a keyword, followed by `(`; macro calls included)?
bool changesState(const Token *token) {
  for (; token->isNot(tok::eof); ++token)
    switch (token->getKind()) {
    case tok::equal:
    case tok::plusequal:
    case tok::minusequal:
    case tok::starequal:
    case tok::slashequal:
    case tok::percentequal:
    case tok::ampequal:
    case tok::pipeequal:
    case tok::caretequal:
    case tok::lesslessequal:
    case tok::greatergreaterequal:
    case tok::plusplus:
    case tok::minusminus:
      return true;
    case tok::identifier:
      // The argument ends with an eof token, so the next token exists.
      if (token[1].is(tok::l_paren))
        return true;
      break;
    default:
      break;
    }
  return false;
}

// ADR-032 M_SIDE_EFFECT_COUNT: is an argument for a parameter that the
// definition used (`info`) expands at two or more positions of its
// replacement list written with a state change? Operands of `#` and `##` do
// not evaluate the argument and are not positions.
bool sideEffect(const MacroInfo &info, const MacroArgs *args) {
  if (!args || !info.isFunctionLike())
    return false;
  llvm::SmallVector<unsigned, 8> positions(info.getNumParams(), 0);
  const auto tokens = info.tokens();
  for (std::size_t i = 0; i < tokens.size(); ++i) {
    const auto *name = tokens[i].getIdentifierInfo();
    const int parameter = name ? info.getParameterNum(name) : -1;
    if (parameter < 0)
      continue;
    const bool operand =
        (i > 0 && tokens[i - 1].isOneOf(tok::hash, tok::hashhash)) ||
        (i + 1 < tokens.size() && tokens[i + 1].is(tok::hashhash));
    if (!operand)
      ++positions[parameter];
  }
  const unsigned count =
      std::min<unsigned>(positions.size(), args->getNumMacroArguments());
  for (unsigned parameter = 0; parameter < count; ++parameter)
    if (positions[parameter] >= 2 &&
        changesState(args->getUnexpArgument(parameter)))
      return true;
  return false;
}

// ADR-029: the expansions of the unit, their nesting and the final tokens
// each produced, taken from Clang's own expansions and token stream.
class ExpansionTree {
public:
  explicit ExpansionTree(const SourceManager &sm) : sm(sm) {}

  const std::vector<ExpansionRecord> &records() const { return all; }

  // The expansion whose name token is at `loc`.
  const ExpansionRecord *named(SourceLocation loc) const {
    const auto found = byName.find(loc);
    return found == byName.end() ? nullptr : &all[found->second];
  }

  void expanded(const Token &name, const MacroInfo &info, const MacroArgs *args,
                bool unresolved, bool condition) {
    const auto loc = name.getLocation();
    const auto parent = parentOf(loc);
    const unsigned level = parent ? all[*parent].level + 1 : 1;
    const auto index = static_cast<unsigned>(all.size());
    all.push_back({loc, info.getDefinitionLoc(), unresolved, condition,
                   sideEffect(info, args), parent ? *parent + 1 : 0, level,
                   level, written(info, args), 0});
    byName.try_emplace(loc, index);
    for (auto up = all[index].parent; up; up = all[up - 1].parent)
      all[up - 1].deepest = std::max(all[up - 1].deepest, level);
    if (args)
      arguments(index, *args);
  }

  // A final token: every expansion its location chain passes through
  // (bodies upwards, arguments both to where they were written and to the
  // macro that took them) produced it once.
  void token(SourceLocation loc) {
    if (loc.isFileID())
      return;
    llvm::SmallVector<SourceLocation, 8> work{loc};
    llvm::SmallVector<unsigned, 8> producers;
    while (!work.empty()) {
      auto at = work.pop_back_val();
      while (at.isMacroID()) {
        const auto &expansion =
            sm.getSLocEntry(sm.getFileID(at)).getExpansion();
        if (expansion.isMacroArgExpansion()) {
          work.push_back(sm.getImmediateSpellingLoc(at));
          at = expansion.getExpansionLocStart();
          continue;
        }
        const auto start = expansion.getExpansionLocStart();
        if (const auto found = byName.find(start);
            found != byName.end() &&
            !llvm::is_contained(producers, found->second))
          producers.push_back(found->second);
        at = start;
      }
    }
    for (const auto index : producers)
      ++all[index].produced;
  }

private:
  // The arguments' tokens of one invocation, as a range per buffer.
  struct Span {
    unsigned begin, end, expansion;
  };

  static unsigned written(const MacroInfo &info, const MacroArgs *args) {
    if (!info.isFunctionLike() || !args)
      return 1;
    const unsigned count = args->getNumMacroArguments();
    unsigned tokens = 0;
    for (unsigned arg = 0; arg < count; ++arg)
      tokens += MacroArgs::getArgLength(args->getUnexpArgument(arg));
    // No comma is written before the empty argument Clang adds for elided
    // variadic arguments.
    const unsigned commas =
        count == 0 ? 0 : count - 1 - (args->isVarargsElidedUse() ? 1 : 0);
    return 3 + tokens + commas;
  }

  void arguments(unsigned expansion, const MacroArgs &args) {
    llvm::SmallDenseMap<FileID, std::pair<unsigned, unsigned>, 2> ranges;
    for (unsigned arg = 0; arg < args.getNumMacroArguments(); ++arg)
      for (const auto *token = args.getUnexpArgument(arg);
           token->isNot(tok::eof); ++token) {
        const auto [id, offset] = sm.getDecomposedLoc(token->getLocation());
        const auto [range, inserted] =
            ranges.try_emplace(id, std::make_pair(offset, offset));
        if (!inserted) {
          range->second.first = std::min(range->second.first, offset);
          range->second.second = std::max(range->second.second, offset);
        }
      }
    for (const auto &[id, range] : ranges) {
      auto &stack = spans[id];
      while (!stack.empty() && stack.back().end < range.first)
        stack.pop_back();
      stack.push_back({range.first, range.second, expansion});
    }
  }

  // ADR-029 supplement: the invocation whose arguments hold `loc` (argument
  // pre-expansion), else the expansion whose tokens hold it (rescan).
  std::optional<unsigned> parentOf(SourceLocation loc) {
    const auto [id, offset] = sm.getDecomposedLoc(loc);
    if (const auto found = spans.find(id); found != spans.end()) {
      auto &stack = found->second;
      while (!stack.empty() && stack.back().end < offset)
        stack.pop_back();
      if (!stack.empty() && stack.back().begin <= offset)
        return stack.back().expansion;
    }
    for (auto at = loc; at.isMacroID();) {
      const auto &expansion = sm.getSLocEntry(sm.getFileID(at)).getExpansion();
      at = expansion.getExpansionLocStart();
      if (expansion.isMacroArgExpansion())
        continue;
      if (const auto found = byName.find(at); found != byName.end())
        return found->second;
    }
    return std::nullopt;
  }

  const SourceManager &sm;
  std::vector<ExpansionRecord> all;
  llvm::DenseMap<SourceLocation, unsigned> byName;
  llvm::DenseMap<FileID, llvm::SmallVector<Span, 2>> spans;
};

// ADR-102: where the identifiers the parser was given, and the names of the
// expanded macros, are written.
using SeenIdentifiers = llvm::DenseSet<SourceLocation>;

class ExpansionCallbacks final : public PPCallbacks {
public:
  ExpansionCallbacks(const Preprocessor &pp, Expansions &unresolved,
                     ExpansionTree &tree, SeenIdentifiers &seen,
                     CompiledText &compiled)
      : pp(pp), unresolved(unresolved), tree(tree), seen(seen),
        compiled(compiled) {}

  // Also called for expansions in #if/#elif expressions; `defined`, #ifdef,
  // #ifndef and #undef do not expand.
  void MacroExpands(const Token &name, const MacroDefinition &definition,
                    clang::SourceRange range, const MacroArgs *args) override {
    const auto *lexer = pp.getCurrentFileLexer();
    const auto &sm = pp.getSourceManager();
    seen.insert(sm.getSpellingLoc(name.getLocation()));
    const auto begin = range.getBegin();
    const auto end = range.getEnd();
    const bool unmapped =
        !fileLocation(sm, begin) || !fileLocation(sm, end) ||
        sm.getFileID(sm.getFileLoc(begin)) != sm.getFileID(sm.getFileLoc(end));
    if (lexer && unmapped)
      ++unresolved[lexer->getFileID()];
    if (const auto *info = definition.getMacroInfo()) {
      tree.expanded(name, *info, args, unmapped,
                    pp.isParsingIfOrElifDirective());
      compiled.expanded(name, *info);
    }
  }

private:
  const Preprocessor &pp;
  Expansions &unresolved;
  ExpansionTree &tree;
  SeenIdentifiers &seen;
  CompiledText &compiled;
};

// ADR-032: the definitions that replaced a different active definition of
// their name, and the definitions a test of a name found, by their name
// tokens (Clang's definition locations).
struct DefinitionEvents {
  llvm::DenseSet<SourceLocation> redefinitions;
  llvm::DenseSet<SourceLocation> tests;
};

class DefinitionCallbacks final : public PPCallbacks {
public:
  DefinitionCallbacks(Preprocessor &pp, DefinitionEvents &out)
      : pp(pp), out(out) {}

  // M_REDEFINITION_COUNT: the cases -Wmacro-redefined reports (Clang's
  // HandleDefineDirective): an active previous definition that is not a
  // language-defined builtin, does not allow redefinition and is not
  // identical to the new one.
  void MacroDefined(const Token &name,
                    const MacroDirective *directive) override {
    const auto *previous = directive->getPrevious();
    if (!previous)
      return;
    const auto active = previous->getDefinition();
    if (!active || active.isUndefined())
      return;
    const auto *other = active.getMacroInfo();
    const auto &info = *cast<DefMacroDirective>(directive)->getInfo();
    if (!languageDefined(*other, name.getIdentifierInfo()->getName()) &&
        !other->isAllowRedefinitionsWithoutWarning() &&
        !info.isIdenticalTo(*other, pp,
                            /*Syntactically=*/pp.getLangOpts().MicrosoftExt))
      out.redefinitions.insert(info.getDefinitionLoc());
  }

  // M_UNUSED_COUNT: `defined`, #ifdef, #ifndef, #elifdef and #elifndef point
  // at the definition they found (none when the name is not defined).
  void Defined(const Token &, const MacroDefinition &definition,
               clang::SourceRange) override {
    tested(definition);
  }
  void Ifdef(SourceLocation, const Token &,
             const MacroDefinition &definition) override {
    tested(definition);
  }
  void Ifndef(SourceLocation, const Token &,
              const MacroDefinition &definition) override {
    tested(definition);
  }
  // The overloads without a definition are the directives Clang did not
  // evaluate.
  using PPCallbacks::Elifdef;
  using PPCallbacks::Elifndef;
  void Elifdef(SourceLocation, const Token &,
               const MacroDefinition &definition) override {
    tested(definition);
  }
  void Elifndef(SourceLocation, const Token &,
                const MacroDefinition &definition) override {
    tested(definition);
  }

private:
  // Clang 18's isLanguageDefinedBuiltin: their redefinition is reported by
  // -Wbuiltin-macro-redefined instead.
  bool languageDefined(const MacroInfo &info, StringRef name) const {
    if (info.isBuiltinMacro())
      return true;
    if (!pp.getSourceManager().isWrittenInBuiltinFile(info.getDefinitionLoc()))
      return false;
    return name.starts_with("__STDC") || name == "__cplusplus" ||
           name.starts_with("__cpp");
  }

  void tested(const MacroDefinition &definition) {
    if (const auto *info = definition.getMacroInfo())
      out.tests.insert(info->getDefinitionLoc());
  }

  Preprocessor &pp;
  DefinitionEvents &out;
};

// ADR-032 supplement: the definitions of the include guard Clang recognized
// for an analyzed file (its controlling macro, as for ADR-002) written in
// that file count as tested: the guard's #ifndef runs before the definition.
std::vector<std::pair<unsigned, SourceLocation>>
guardDefinitions(const Preprocessor &pp,
                 const std::vector<const std::vector<FileID> *> &analyzed) {
  std::vector<std::pair<unsigned, SourceLocation>> result;
  const auto &sm = pp.getSourceManager();
  for (unsigned file = 0; file < analyzed.size(); ++file) {
    if (analyzed[file]->empty())
      continue;
    const auto entry = sm.getFileEntryRefForID(analyzed[file]->front());
    const auto *info =
        entry ? pp.getHeaderSearchInfo().getExistingFileInfo(*entry) : nullptr;
    if (!info || !info->ControllingMacro)
      continue;
    for (const auto *directive =
             pp.getLocalMacroDirectiveHistory(info->ControllingMacro);
         directive; directive = directive->getPrevious())
      if (const auto *definition = dyn_cast<DefMacroDirective>(directive))
        result.emplace_back(file, definition->getInfo()->getDefinitionLoc());
  }
  return result;
}

// ADR-027 PP_UNDEFINED_MACRO_COUNT: the identifiers Clang evaluated as 0 in
// an #if/#elif expression, which are the ones -Wundef reports
// (warn_pp_undef_identifier): an operand the short circuit skipped, the
// operand of `defined` and the `__has_*` operators are not among them. A name
// a macro produced (in its expansion or its arguments) has a macro location
// and is not counted. Per file inclusion, the names written in it.
using UndefinedNames = std::map<FileID, std::set<std::string>>;

// ADR-069: the Clang warnings recorded as findings, by option name: for the
// uninitialized, the format string and the NULL and bounds rules.
constexpr llvm::StringLiteral findingOptions[] = {
    "uninitialized",
    "sometimes-uninitialized",
    "conditional-uninitialized",
    "format",
    "format-security",
    "format-extra-args",
    "format-insufficient-args",
    "nonnull",
    "null-dereference",
    "array-bounds",
    "array-bounds-pointer-arithmetic",
};

// ADR-068: the warning groups that say an attribute is unknown or ignored for
// the target.
constexpr llvm::StringLiteral kAttributeGroups[] = {"unknown-attributes",
                                                    "ignored-attributes"};

bool attributeWarning(unsigned id) {
  const auto group = DiagnosticIDs::getWarningOptionForDiag(id);
  return llvm::is_contained(kAttributeGroups, group);
}

// Maps each of those warning groups to a remark, wherever it is mapped: the
// command's -W, -w and -Werror never reach the invocation (ADR-016) and a
// remark is left alone by them, so the same warnings are found whatever the
// command says. A group that holds other warnings (-Wformat) maps them too;
// the consumer keeps only the options above. The analysis never fails on
// them: a remark is no error, whatever a pragma says.
void revealFindings(DiagnosticsEngine &diags, SourceLocation loc) {
  for (const auto &option : findingOptions)
    diags.setSeverityForGroup(diag::Flavor::WarningOrError, option,
                              diag::Severity::Remark, loc);
}

// ADR-016: the invocation drops the command's warning options, and no warning
// affects the analysis. Clang runs the flow-sensitive checks (ADR-069) only
// when warnings are not all ignored, so they are not ignored by the flag (-w)
// but by their mapping: every warning and extension that is not an error by
// default is mapped to ignored, the way -w treats them, wherever it is
// mapped again (a `#pragma diagnostic error` does not make one an error).
// The warning ADR-027 reads (warn_pp_undef_identifier), those of ADR-069 and
// the attribute groups of ADR-068 are then mapped to remarks, which -w and
// -Werror leave alone, so they reach FrontendDiagnostics (ADR-027 supplement).
void mapWarnings(DiagnosticsEngine &diags, SourceLocation loc) {
  std::vector<diag::kind> all;
  diags.getDiagnosticIDs()->getAllDiagnostics(diag::Flavor::WarningOrError,
                                              all);
  for (const auto id : all)
    if (DiagnosticIDs::isBuiltinWarningOrExtension(id) &&
        !DiagnosticIDs::isDefaultMappingAsError(id))
      diags.setSeverity(id, diag::Severity::Ignored, loc);
  diags.setSeverity(diag::warn_pp_undef_identifier, diag::Severity::Remark,
                    loc);
  revealFindings(diags, loc);
  for (const auto &group : kAttributeGroups)
    if (diags.setSeverityForGroup(diag::Flavor::WarningOrError, group,
                                  diag::Severity::Remark, loc))
      throw std::logic_error("unknown warning group");
}

// A `#pragma clang|GCC diagnostic` in the source may map the warnings again;
// they are mapped again from there.
class UndefinedPragmas final : public PPCallbacks {
public:
  explicit UndefinedPragmas(DiagnosticsEngine &diags) : diags(diags) {}

  void PragmaDiagnostic(SourceLocation loc, StringRef, diag::Severity,
                        StringRef) override {
    mapWarnings(diags, loc);
  }

  void PragmaDiagnosticPop(SourceLocation loc, StringRef) override {
    mapWarnings(diags, loc);
  }

private:
  DiagnosticsEngine &diags;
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

// ADR-069: one reported warning of the rules' set, before it is placed.
struct RawFinding {
  std::string option;
  std::string message;
  SourceLocation at;
};

// Every error withholds E for the whole TU (ADR-016); warnings are ignored by
// the invocation. The -Wundef remarks give the undefined names (ADR-027); the
// remarks of the rules' warnings are the findings (ADR-069).
class FrontendDiagnostics final : public DiagnosticConsumer {
public:
  FrontendDiagnostics(std::vector<ProfileDiagnostic> &out,
                      UndefinedNames &undefined,
                      std::vector<RawFinding> &findings,
                      std::vector<AttributeWarning> &attributeWarnings)
      : out(out), undefined(undefined), findings(findings),
        attributeWarnings(attributeWarnings) {}

  ProfileDiagnosticCode errorCode = ProfileDiagnosticCode::FrontendError;
  bool missingHeader = false;
  // ADR-093: a diagnostic after which a file the unit reads may not have been
  // read. A fatal one also silences every diagnostic that follows.
  bool mayMissReads = false;

  void HandleDiagnostic(DiagnosticsEngine::Level level,
                        const Diagnostic &info) override {
    DiagnosticConsumer::HandleDiagnostic(level, info);
    const auto id = info.getID();
    if (id == diag::warn_pp_undef_identifier && info.hasSourceManager())
      if (const auto loc = info.getLocation(); loc.isFileID())
        undefined[info.getSourceManager().getFileID(loc)].insert(
            info.getArgIdentifier(0)->getName().str());
    if (attributeWarning(id))
      if (auto warning = attributeWarningOf(info))
        attributeWarnings.push_back(std::move(*warning));
    if (level == DiagnosticsEngine::Remark) {
      const auto option = DiagnosticIDs::getWarningOptionForDiag(id);
      if (llvm::is_contained(findingOptions, option)) {
        llvm::SmallString<128> text;
        info.FormatDiagnostic(text);
        findings.push_back({("-W" + option).str(), text.str().str(),
                            info.getLocation()});
      }
      return;
    }
    if (level < DiagnosticsEngine::Error)
      return;
    mayMissReads |= level == DiagnosticsEngine::Fatal ||
                    (id >= diag::DIAG_START_LEX && id < diag::DIAG_START_PARSE);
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
  UndefinedNames &undefined;
  std::vector<RawFinding> &findings;
  std::vector<AttributeWarning> &attributeWarnings;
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
// not by spelling (symlinks, Windows path forms). The embedded builtin headers
// (ADR-037) are below no host directory.
bool under(const llvm::sys::fs::UniqueID &root, llvm::StringRef path) {
  if (isBuiltinPath(path))
    return false;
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

std::string realPath(llvm::vfs::FileSystem &fs, llvm::StringRef path) {
  llvm::SmallString<256> real;
  if (fs.getRealPath(path, real))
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
    auto &fs = sm.getFileManager().getVirtualFileSystem();
    auto path =
        realPath(fs, absolutePath(sm.getFileManager(), it->first.getName()));
    if (under(root, path))
      headers.try_emplace(std::move(path),
                          ReadHeader{sha256Hex(*data), *data, &file});
  }
  return headers;
}

EffectiveValue effectiveValue(const FunctionEvidence &fn,
                              std::vector<AccessRecord> accesses) {
  const auto &complexity = fn.complexity;
  const auto total = complexity.exact();
  if (!total)
    return EffectiveUnavailable::UnresolvedEffectiveStructure;
  const auto &origins = *complexity.observed;
  // ADR-065: each access counts once in each value whose property it has.
  const auto volatileAccesses =
      std::count_if(fn.accesses.begin(), fn.accesses.end(),
                    [](const Access &access) { return access.isVolatile; });
  const auto registerAccesses = std::count_if(
      fn.accesses.begin(), fn.accesses.end(),
      [](const Access &access) { return access.registerMatch.has_value(); });
  const EffectiveCounts counts{*total,
                               origins.source,
                               origins.macroBody,
                               origins.builtinOrGenerated,
                               origins.unresolved,
                               complexity.conditionalActive,
                               complexity.unresolvedMacro,
                               fn.statements,
                               fn.cognitive,
                               fn.nesting,
                               fn.mutations,
                               fn.dereferences,
                               fn.globalAccesses,
                               fn.continuations,
                               fn.locals,
                               fn.exitPoints,
                               fn.bitwise,
                               volatileAccesses,
                               registerAccesses,
                               std::move(accesses)};
  // ADR-002: E_TOTAL = E_SOURCE + E_MACRO_BODY + E_BUILTIN_OR_GENERATED +
  // E_UNRESOLVED; E_CONDITIONAL_ACTIVE_COUNT is never added.
  if (counts.total != counts.source + counts.macroBody +
                          counts.builtinOrGenerated + counts.unresolved)
    throw std::logic_error("E total differs from the sum of its origins");
  if (counts.unresolvedMacro > counts.unresolved)
    throw std::logic_error("more unresolved macro points than unresolved");
  return counts;
}

// The published E values of a function (ADR-024 compares them all), as the
// warning of ADR-083 names them.
constexpr std::pair<const char *, int64_t EffectiveCounts::*> kEffectiveCounts[] =
    {{"E_COMPLEXITY", &EffectiveCounts::total},
     {"E_SOURCE", &EffectiveCounts::source},
     {"E_MACRO_BODY", &EffectiveCounts::macroBody},
     {"E_BUILTIN_OR_GENERATED", &EffectiveCounts::builtinOrGenerated},
     {"E_UNRESOLVED", &EffectiveCounts::unresolved},
     {"E_CONDITIONAL_ACTIVE_COUNT", &EffectiveCounts::conditionalActive},
     {"unresolved points of MACRO_TRACE_COVERAGE",
      &EffectiveCounts::unresolvedMacro},
     {"STATEMENT_COUNT", &EffectiveCounts::statements},
     {"COGNITIVE_COMPLEXITY", &EffectiveCounts::cognitive},
     {"NESTING_DEPTH", &EffectiveCounts::nesting},
     {"STATE_MUTATION_COUNT", &EffectiveCounts::mutations},
     {"POINTER_DEREFERENCE_COUNT", &EffectiveCounts::dereferences},
     {"GLOBAL_ACCESS_COUNT", &EffectiveCounts::globalAccesses},
     {"CONTINUATION_COUNT", &EffectiveCounts::continuations},
     {"LOCAL_VARIABLE_COUNT", &EffectiveCounts::locals},
     {"EXIT_POINT_COUNT", &EffectiveCounts::exitPoints},
     {"BITWISE_EXPRESSION_COUNT", &EffectiveCounts::bitwise},
     {"VOLATILE_ACCESS_COUNT", &EffectiveCounts::volatileAccesses},
     {"REGISTER_ACCESS_COUNT", &EffectiveCounts::registerAccesses}};

std::string accessesText(const std::vector<AccessRecord> &accesses) {
  std::string text;
  for (const auto &access : accesses) {
    if (!text.empty())
      text += ", ";
    text += std::to_string(access.position[0]) + ":" +
            std::to_string(access.position[1]);
    switch (access.kind) {
    case AccessKind::Read:
      text += " read";
      break;
    case AccessKind::Write:
      text += " write";
      break;
    case AccessKind::ReadWrite:
      text += " read_write";
      break;
    }
    if (access.isVolatile)
      text += " volatile";
    if (access.registerMatch)
      text += " register";
    if (access.macro)
      text += " " + *access.macro;
    text += " x" + std::to_string(access.count);
  }
  return "accesses [" + text + "]";
}

// ADR-083: what the unit's readings of one definition give it, in reading
// order. `definitions` and `values` are aligned. A warning, at the first
// reading, says what the readings give differently except the name (the
// consumer compares the names of every unit and profile, ADR-022).
FunctionEffect
mergeReadings(const SourceManager &sm, SourceLocation at,
              const std::vector<ClangDefinition> &definitions,
              const std::vector<EffectiveValue> &values,
              std::vector<ProfileDiagnostic> &diagnostics) {
  FunctionEffect result{values.front(), {}, {}, std::nullopt};
  for (const auto &definition : definitions)
    if (!llvm::is_contained(result.definitions, definition))
      result.definitions.push_back(definition);
  std::vector<const EffectiveCounts *> counts;
  for (const auto &value : values) {
    if (const auto *known = std::get_if<EffectiveCounts>(&value)) {
      counts.push_back(known);
      continue;
    }
    // Agreement cannot be confirmed without it (ADR-024).
    result.value = value;
    counts.clear();
    break;
  }
  std::vector<std::string> texts(values.size());
  const auto add = [&](std::size_t reading, const std::string &text) {
    texts[reading] += (texts[reading].empty() ? "" : ", ") + text;
  };
  const auto differs = [](const auto &range, auto of) {
    return std::any_of(range.begin(), range.end(), [&](const auto &one) {
      return !(of(one) == of(range.front()));
    });
  };
  for (const auto &[name, member] : kEffectiveCounts) {
    const auto of = [member = member](const auto *one) { return one->*member; };
    if (!differs(counts, of))
      continue;
    result.value = EffectiveUnavailable::InclusionDependent;
    for (std::size_t i = 0; i < counts.size(); ++i)
      add(i, std::string(name) + " " + std::to_string(of(counts[i])));
  }
  if (differs(counts, [](const auto *one) { return one->accesses; })) {
    result.value = EffectiveUnavailable::InclusionDependent;
    for (std::size_t i = 0; i < counts.size(); ++i)
      add(i, accessesText(counts[i]->accesses));
  }
  if (differs(definitions, [](const auto &one) { return one.internalLinkage; }))
    for (std::size_t i = 0; i < definitions.size(); ++i)
      add(i, definitions[i].internalLinkage ? "internal linkage"
                                            : "external linkage");
  if (differs(definitions, [](const auto &one) { return one.interrupt; }))
    for (std::size_t i = 0; i < definitions.size(); ++i)
      add(i, "interrupt attributes [" +
                 llvm::join(definitions[i].interrupt.attributes, ", ") +
                 "], ignored attribute " +
                 (definitions[i].interrupt.ignoredAttribute ? "true"
                                                            : "false"));
  if (texts.front().empty())
    return result;
  std::vector<std::string> distinct;
  for (std::size_t i = 0; i < texts.size(); ++i) {
    auto text = definitions[i].name + ": " + texts[i];
    if (!llvm::is_contained(distinct, text))
      distinct.push_back(std::move(text));
  }
  ProfileDiagnostic diagnostic{
      ProfileDiagnosticCode::InclusionDependent, false,
      "this translation unit reads the function several times, with different "
      "values: " +
          llvm::join(distinct, "; "),
      std::nullopt, std::nullopt};
  locate(sm, at, diagnostic);
  diagnostics.push_back(std::move(diagnostic));
  return result;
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
    result.push_back({key.first, key.second, points.resolved, points.unresolved,
                      points.statements, points.expressions,
                      points.continuations});
  return result;
}

// ADR-026: the macro definitions of the analyzed files, by their S indexes.
class AnalyzedMacros {
public:
  AnalyzedMacros(const SourceManager &sm,
                 const llvm::DenseMap<FileID, unsigned> &files,
                 const std::vector<const IndexedMain *> &indexes,
                 const ExpansionTree &tree)
      : sm(sm), files(files), indexes(indexes), tree(tree) {}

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
    // The last definition whose name precedes `loc`: a replacement list
    // follows its name in the same directive. Definitions are in source
    // order by name; an empty replacement list is [0, 0), so the search is
    // not by the lists.
    const auto &macros = indexes[at->first]->index().macros;
    const auto next =
        std::upper_bound(macros.begin(), macros.end(), at->second,
                         [](unsigned offset, const SourceMacro &m) {
                           return offset < m.nameOffset;
                         });
    if (next == macros.begin())
      return std::nullopt;
    const auto &candidate = *std::prev(next);
    if (at->second < candidate.bodyBegin || at->second >= candidate.bodyEnd)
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
    const auto *expansion = tree.named(start);
    if (!expansion)
      return std::nullopt;
    return named(expansion->definition);
  }

  // Each analyzed file's definitions as this unit used them.
  std::vector<MacroUses>
  uses(const Conditionals &conditionals,
       const std::vector<const std::vector<FileID> *> &inclusions,
       const DefinitionEvents &events,
       const std::vector<std::pair<unsigned, SourceLocation>> &guards) const {
    std::vector<MacroUses> result(indexes.size());
    for (unsigned file = 0; file < indexes.size(); ++file) {
      const auto &macros = indexes[file]->index().macros;
      for (unsigned definition = 0; definition < macros.size(); ++definition)
        if (skippedEverywhere(conditionals, *inclusions[file],
                              macros[definition].nameOffset))
          result[file].skipped.push_back(definition);
    }
    for (const auto &record : tree.records()) {
      const auto key = named(record.definition);
      // Counted where the invocation's name is written in an analyzed file.
      const auto spelling = sm.getSpellingLoc(record.name);
      const auto at = located(spelling);
      if (!key || !at)
        continue;
      auto &uses = result[key->first];
      uses.references.push_back({key->second, *at});
      if (record.unresolved)
        uses.unresolvedExpansions.push_back({key->second, *at});
      // ADR-029: a source call is written outside every replacement list and
      // outside #if/#elif expressions.
      if (!record.condition && !body(spelling))
        uses.expansions.push_back(
            {key->second, *at, record.produced, record.written,
             record.deepest - record.level + 1, record.sideEffect});
    }
    for (const auto loc : events.redefinitions)
      if (const auto key = named(loc))
        result[key->first].redefined.push_back(key->second);
    for (const auto loc : events.tests)
      if (const auto key = named(loc))
        result[key->first].tested.push_back(key->second);
    for (const auto &[file, loc] : guards)
      if (const auto key = named(loc); key && key->first == file)
        result[file].tested.push_back(key->second);
    for (auto &uses : result) {
      for (auto *definitions : {&uses.redefined, &uses.tested}) {
        llvm::sort(*definitions);
        definitions->erase(
            std::unique(definitions->begin(), definitions->end()),
            definitions->end());
      }
      for (auto *references : {&uses.references, &uses.unresolvedExpansions}) {
        llvm::sort(*references);
        references->erase(std::unique(references->begin(), references->end()),
                          references->end());
      }
      llvm::sort(uses.expansions);
      uses.expansions.erase(
          std::unique(uses.expansions.begin(), uses.expansions.end()),
          uses.expansions.end());
    }
    return result;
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
  const ExpansionTree &tree;
};

// What one translation unit observed: the AST evidence of every analyzed
// file and the preprocessing of each inclusion.
struct Observed {
  ASTContext &ctx;
  const AstEvidence &evidence;
  const Conditionals &conditionals;
  const Expansions &expansions;
  const UndefinedNames &undefined;
  // ADR-062: where a file location is among the unit's analyzed files; none
  // outside them.
  std::function<std::optional<FilePlace>(SourceLocation)> analyzedAt;
  const IncludedAt &includedAt;
  // ADR-068: where the unit's -Wunknown-attributes and -Wignored-attributes
  // diagnostics are (without ADR-092's attributes), and those of them that made
  // the judgement of a function unknown.
  const std::vector<AttributeWarning> &attributeWarnings;
  DecidingAttributes &decidingAttributes;
  const SeenIdentifiers &seenIdentifiers;
  // ADR-119: by the index of the definition in `evidence`.
  const std::vector<std::string> &compiledFunctions;
  const std::vector<std::string> &compiledVariables;
};

// Sorted and distinct.
std::vector<std::string> distinct(std::vector<std::string> values) {
  llvm::sort(values);
  values.erase(std::unique(values.begin(), values.end()), values.end());
  return values;
}

// ADR-065: the accesses of `fn`, a function of `file` (whose inclusions in the
// unit are `inclusions`), merged by position, kind, flags and macro. The
// position is the expansion location where the target starts; one in a file
// an #include in the body entered is that directive's `#` in the function's
// file. The macro is the name of the outermost expansion the target's start
// comes from.
std::vector<AccessRecord> accessRecords(const Observed &observed,
                                        const IndexedMain &file,
                                        llvm::ArrayRef<FileID> inclusions,
                                        const FunctionEvidence &fn) {
  const auto &sm = observed.ctx.getSourceManager();
  std::map<std::tuple<Position, AccessKind, bool, std::optional<RegisterMatch>,
                      std::optional<std::string>>,
           int64_t>
      counts;
  for (const auto &access : fn.accesses) {
    const auto begin = access.target->getBeginLoc();
    auto at = sm.getExpansionLoc(begin);
    while (at.isValid() && !llvm::is_contained(inclusions, sm.getFileID(at)))
      at = observed.includedAt.lookup(sm.getFileID(at));
    if (at.isInvalid())
      throw std::logic_error("an access outside its function's file");
    std::optional<std::string> macro;
    if (begin.isMacroID())
      macro = Lexer::getSourceText(
                  CharSourceRange::getTokenRange(sm.getExpansionLoc(begin)), sm,
                  observed.ctx.getLangOpts())
                  .str();
    ++counts[{position(file.bytes(), sm.getFileOffset(at)), access.kind,
              access.isVolatile, access.registerMatch, std::move(macro)}];
  }
  std::vector<AccessRecord> result;
  for (auto &[key, count] : counts) {
    const auto &[at, kind, isVolatile, registerMatch, macro] = key;
    result.push_back({at, kind, isVolatile, registerMatch, macro, count});
  }
  return result;
}

// ADR-025 R2: for each function of the file, whether the arms `selected` make
// its (`{`, `}`) pair exist. The pair's condition is a formula over the arms
// whose operands have smaller indexes.
std::vector<char> pairsExisting(const SourceIndex &index,
                                const std::vector<unsigned> &selected) {
  std::vector<char> isSelected(index.arms.size(), 0);
  for (const auto arm : selected)
    isSelected[arm] = 1;
  std::vector<char> holds(index.pairConditions.size(), 0);
  const auto at = [&](std::uint32_t node) {
    return node == kNoCondition || holds[node];
  };
  for (std::size_t i = 0; i < index.pairConditions.size(); ++i) {
    const auto &node = index.pairConditions[i];
    switch (node.kind) {
    case PairConditionKind::Arm:
      holds[i] = isSelected[node.arm] && at(node.first);
      break;
    case PairConditionKind::NotArm:
      holds[i] = !isSelected[node.arm] && at(node.first);
      break;
    case PairConditionKind::Join:
      holds[i] = at(node.first) || at(node.second);
      break;
    }
  }
  std::vector<char> exists;
  for (const auto &function : index.functions)
    exists.push_back(at(function.condition));
  return exists;
}

// ADR-069: the outermost macro written in the file (one of its inclusions)
// whose expansion produced `loc`; none for a location written in the file.
std::optional<std::string> outermostMacro(const SourceManager &sm,
                                          const LangOptions &lang,
                                          llvm::ArrayRef<FileID> inclusions,
                                          SourceLocation loc) {
  if (!loc.isMacroID())
    return std::nullopt;
  const auto begin = sm.getExpansionRange(loc).getBegin();
  if (!llvm::is_contained(inclusions, sm.getFileID(begin)))
    return std::nullopt;
  const auto name = Lexer::getSourceText(
      CharSourceRange::getTokenRange(begin, begin), sm, lang);
  if (name.empty())
    return std::nullopt;
  return name.str();
}

// ADR-109: the file location of a token, as SourceManager::getFileLoc finds it:
// where the token itself is written (in a macro's argument too), or (`made`)
// the macro name written in a file whose expansion gives it.
SourceLocation writtenAt(const SourceManager &sm, SourceLocation loc,
                         bool &made) {
  made = false;
  while (loc.isMacroID()) {
    if (sm.isMacroArgExpansion(loc)) {
      loc = sm.getImmediateSpellingLoc(loc);
    } else {
      loc = sm.getImmediateExpansionRange(loc).getBegin();
      made = true;
    }
  }
  return loc;
}

// ADR-109: the place of the variable name at `loc`, used by code of the
// analyzed file `owner`.
VariablePosition variablePosition(const Observed &observed, unsigned owner,
                                  SourceLocation loc) {
  const auto &sm = observed.ctx.getSourceManager();
  bool made = false;
  auto at = writtenAt(sm, loc, made);
  VariablePosition result;
  if (made && observed.analyzedAt(at)) {
    llvm::SmallString<32> buffer;
    result.macro =
        Lexer::getSpelling(at, buffer, sm, observed.ctx.getLangOpts()).str();
  }
  for (; at.isValid(); at = observed.includedAt.lookup(sm.getFileID(at))) {
    const auto place = observed.analyzedAt(at);
    if (!place)
      continue;
    const auto [file, line, column] = *place;
    result.at.emplace_back(file, line);
    if (file == owner || file == 0)
      return result;
  }
  throw std::logic_error("a use of a variable outside the unit's files");
}

// ADR-102: the runs of the file's written identifiers that no inclusion saw.
std::vector<std::pair<uint32_t, uint32_t>>
unseenIdentifiers(const SourceManager &sm, const SeenIdentifiers &seen,
                  const IndexedMain &file, llvm::ArrayRef<FileID> inclusions) {
  std::vector<std::pair<uint32_t, uint32_t>> runs;
  const auto &written = file.index().identifiers;
  for (uint32_t at = 0; at < written.size(); ++at) {
    if (llvm::any_of(inclusions, [&](FileID id) {
          return seen.contains(sm.getComposedLoc(id, written[at].offset));
        }))
      continue;
    if (!runs.empty() && runs.back().second == at)
      ++runs.back().second;
    else
      runs.push_back({at, at + 1});
  }
  return runs;
}

// The E of the functions written in one analyzed file, whose inclusions in
// the translation unit are `inclusions` (none: the unit read the file but did
// not enter it, so none of its functions is compiled). ADR-046: `placed`
// receives, per definition of the AST evidence, its record in this file
// (numbered `fileNumber`); the definitions of one written body have one record
// (ADR-083).
FileEffects fileEffects(const Observed &observed, const IndexedMain &file,
                        llvm::ArrayRef<FileID> inclusions, unsigned fileNumber,
                        std::vector<std::optional<CalleeRecord>> &placed,
                        std::vector<ProfileDiagnostic> &diagnostics) {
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
  result.unseenIdentifiers =
      unseenIdentifiers(sm, observed.seenIdentifiers, file, inclusions);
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

  // What the readings of one definition (its AST evidence, in reading order)
  // give it.
  const auto effectOf = [&](const std::vector<std::size_t> &readings) {
    std::vector<ClangDefinition> definitions;
    std::vector<EffectiveValue> values;
    std::vector<std::vector<MacroContribution>> macros;
    std::vector<std::string> compiled;
    for (const auto i : readings) {
      const auto &fn = evidence.functions[i];
      compiled.push_back(observed.compiledFunctions[i]);
      definitions.push_back(
          {fn.definition->getNameAsString(),
           !fn.definition->hasExternalFormalLinkage(),
           interruptOf(sm, *fn.definition, observed.attributeWarnings,
                       observed.decidingAttributes)});
      values.push_back(
          effectiveValue(fn, accessRecords(observed, file, inclusions, fn)));
      if (!std::holds_alternative<EffectiveCounts>(values.back()))
        continue;
      auto points = contributions(fn);
      if (!llvm::is_contained(macros, points))
        macros.push_back(std::move(points));
    }
    auto effect = mergeReadings(
        sm, evidence.functions[readings.front()].definition->getLocation(),
        definitions, values, diagnostics);
    effect.macros = std::move(macros);
    effect.compiled = distinct(std::move(compiled));
    return effect;
  };
  result.source.assign(functions.size(),
                       {EffectiveUnavailable::UnmatchedFunction, {}, {}, {}});
  llvm::DenseSet<std::size_t> paired;
  std::map<std::size_t, std::vector<std::size_t>> readingsOf;
  for (const auto &pair : matching.pairs) {
    const auto found = candidates.find(pair.effectiveIndex);
    if (found == candidates.end())
      throw std::logic_error("paired definition without E evidence");
    readingsOf[pair.sourceIndex].push_back(found->second);
    placed[found->second] = CalleeRecord{
        fileNumber, false, static_cast<unsigned>(pair.sourceIndex)};
    paired.insert(found->second);
  }
  for (const auto &[index, readings] : readingsOf)
    result.source[index] = effectOf(readings);
  // ADR-016: an unmatched S function that does not exist in this profile is
  // not applicable. A (`{`, `}`) pair (ADR-025 R2) exists in a profile when
  // the arms it was formed from are the ones the profile selected, including
  // the unwritten false side of an `#if` without `#else`; a function whose
  // head is in a skipped arm is such a case. A file the unit did not enter
  // has no function.
  std::vector<char> exists;
  for (std::size_t i = 0; i < functions.size(); ++i) {
    if (!std::holds_alternative<EffectiveUnavailable>(result.source[i].value) ||
        std::get<EffectiveUnavailable>(result.source[i].value) !=
            EffectiveUnavailable::UnmatchedFunction)
      continue;
    if (exists.empty())
      exists = pairsExisting(file.index(), *result.selectedArms);
    if (inclusions.empty() || !exists[i])
      result.source[i].value = EffectiveUnavailable::NotApplicable;
  }
  // The definitions no S function corresponds to, those with the same written
  // braces together (ADR-083), in the order of the first.
  std::vector<std::vector<std::size_t>> others;
  std::map<std::pair<std::size_t, std::size_t>, std::size_t> writtenOthers;
  for (const auto i : own) {
    if (paired.contains(i))
      continue;
    const auto definition = definitionOf.find(i);
    if (definition == definitionOf.end())
      throw std::logic_error("E definition without correspondence evidence");
    const auto &braces = matching.definitions[definition->second].braces;
    if (braces) {
      const auto [at, first] = writtenOthers.try_emplace(
          std::pair(braces->open, braces->close), others.size());
      if (!first) {
        others[at->second].push_back(i);
        continue;
      }
    }
    others.push_back({i});
  }
  for (const auto &readings : others) {
    const auto &fn = *evidence.functions[readings.front()].definition;
    std::optional<WrittenBraces> written;
    if (const auto &braces =
            matching.definitions[definitionOf.find(readings.front())->second]
                .braces) {
      const auto at = [&](std::size_t offset) {
        return position(file.bytes(), static_cast<unsigned>(offset));
      };
      written = WrittenBraces{at(braces->open), at(braces->close)};
    }
    for (const auto i : readings)
      placed[i] = CalleeRecord{
          fileNumber, true, static_cast<unsigned>(result.effectiveOnly.size())};
    result.effectiveOnly.push_back({effectOf(readings),
                                    fileRange(sm, observed.ctx.getLangOpts(),
                                              file.bytes(), inclusions, fn),
                                    written});
  }
  // ADR-051, ADR-085: where the definition's name is written in this file.
  std::map<std::pair<Position, std::string>, VariableDefinition> variables;
  for (std::size_t i = 0; i < evidence.variables.size(); ++i) {
    const auto *var = evidence.variables[i];
    const auto at = sm.getExpansionLoc(var->getLocation());
    if (!llvm::is_contained(inclusions, sm.getFileID(at)))
      continue;
    const auto type = observed.ctx.getBaseElementType(var->getType());
    // An attribute of a declaration is also one of those after it.
    const auto &last = *var->getMostRecentDecl();
    const auto written = position(file.bytes(), sm.getFileOffset(at));
    const auto name = var->getNameAsString();
    const auto [found, first] = variables.try_emplace({written, name});
    if (first)
      found->second = {name,
                       written,
                       !var->hasExternalFormalLinkage(),
                       type.isConstQualified(),
                       type.isVolatileQualified(),
                       last.hasAttr<UsedAttr>() || last.hasAttr<RetainAttr>() ||
                           last.hasAttr<WeakAttr>(),
                       outermostMacro(sm, observed.ctx.getLangOpts(),
                                      inclusions, var->getLocation()),
                       {}};
    found->second.compiled.push_back(observed.compiledVariables[i]);
  }
  result.variables.emplace();
  for (auto &[key, variable] : variables) {
    variable.compiled = distinct(std::move(variable.compiled));
    result.variables->push_back(std::move(variable));
  }
  // ADR-059: where each definition's keyword is spelled in this file. One
  // spelled in a macro's replacement list is at a position the file's S index
  // has no entity for; the consumer leaves it out.
  std::set<RecordEffect> records;
  for (const auto &record : evidence.records) {
    if (!llvm::is_contained(inclusions, sm.getFileID(record.keyword)))
      continue;
    // ADR-062: a definition by its keyword as ADR-059 places a record (one in
    // a macro's replacement list is placed in the `#define`, where no record
    // entity is); a member where its name is spelled, or, for a name spelled
    // in a macro of a file that is not analyzed, where that macro is expanded.
    std::set<MemberTarget> targets;
    for (const auto &[member, target] : record.targets) {
      const auto to =
          observed.analyzedAt(sm.getSpellingLoc(target->getBeginLoc()));
      auto from = observed.analyzedAt(sm.getSpellingLoc(member));
      if (!from)
        from = observed.analyzedAt(sm.getFileLoc(member));
      if (to && from)
        targets.insert({*from, *to});
    }
    records.insert({position(file.bytes(), sm.getFileOffset(record.keyword)),
                    record.members, record.pointers, record.dimensions,
                    record.nesting, record.bitFields, record.layout,
                    std::vector<MemberTarget>(targets.begin(), targets.end())});
  }
  result.records.emplace(records.begin(), records.end());
  // ADR-107.
  std::set<EnumEvidence> enums;
  for (const auto &definition : evidence.enums)
    if (definition.at[0] == fileNumber)
      enums.insert(definition);
  result.enums.emplace();
  for (const auto &one : enums)
    result.enums->push_back({{one.at[1], one.at[2]},
                             one.name,
                             one.sizeBits,
                             one.isSigned,
                             one.constants});
  // ADR-064: the integer declarations written in this file. One written
  // where the unit read the file several times counts once per distinct
  // (position, fixed width) entry, as often as the reading with the most
  // such declarations has them (declarations from one macro expansion share
  // a position).
  using Declared = std::pair<Position, bool>;
  std::map<FileID, std::map<Declared, int64_t>> perInclusion;
  for (const auto &declaration : evidence.integerDeclarations) {
    const auto id = sm.getFileID(declaration.at);
    if (llvm::is_contained(inclusions, id))
      ++perInclusion[id][{position(file.bytes(),
                                   sm.getFileOffset(declaration.at)),
                          declaration.fixedWidth}];
  }
  std::map<Declared, int64_t> declared;
  for (const auto &[id, entries] : perInclusion)
    for (const auto &[entry, count] : entries)
      declared[entry] = std::max(declared[entry], count);
  TypeDeclarations types{0, 0};
  for (const auto &[entry, count] : declared) {
    types.integers += count;
    if (entry.second)
      types.fixedWidth += count;
  }
  result.typeDeclarations = types;
  return result;
}

// ADR-046: what one function calls, each callee once, summed over the unit's
// readings of it (`readings`, ADR-083). `evidenceOf` finds a definition's AST
// evidence; `placed` its record. ADR-069: the calls' places, in the file whose
// bytes and inclusions are given.
FunctionCalls
callsOf(const std::vector<const FunctionEvidence *> &readings,
        const llvm::DenseMap<const FunctionDecl *, std::size_t> &evidenceOf,
        const std::vector<std::optional<CalleeRecord>> &placed,
        const SourceManager &sm, const LangOptions &lang,
        llvm::StringRef bytes, llvm::ArrayRef<FileID> inclusions) {
  // (record, name, external linkage) -> count; a record sorts first.
  std::map<std::tuple<bool, unsigned, bool, unsigned, std::string, bool>,
           int64_t>
      counts;
  // (position, name, macro) -> count over the readings, most in one.
  using Site = std::tuple<Position, std::string, std::optional<std::string>>;
  std::map<Site, std::pair<int64_t, int64_t>> sites;
  FunctionCalls result{{}, 0, {}};
  for (const auto *fn : readings) {
    result.indirect += fn->indirectCalls;
    std::map<Site, int64_t> own;
    for (const auto &[callee, at] : fn->named) {
      const auto offset = fileOffset(sm, inclusions, at);
      if (!offset)
        throw std::logic_error("a call without a position in its file");
      ++own[{position(bytes, *offset), callee->getNameAsString(),
             outermostMacro(sm, lang, inclusions, at)}];
    }
    for (const auto &[site, count] : own) {
      auto &[total, most] = sites[site];
      total += count;
      most = std::max(most, count);
    }
    for (const auto *callee : fn->calls) {
      const bool external = callee->isExternallyVisible();
      std::optional<CalleeRecord> record;
      if (const auto *definition = callee->getDefinition())
        if (const auto found = evidenceOf.find(definition);
            found != evidenceOf.end())
          record = placed[found->second];
      const auto name = callee->getNameAsString();
      ++counts[record
                   ? std::tuple(false, record->file, record->effectiveOnly,
                                record->index, name, external)
                   : std::tuple(true, 0u, false, 0u, name, external)];
    }
  }
  for (const auto &[site, count] : sites) {
    const auto &[at, name, macro] = site;
    result.sites.push_back({name, at, macro, count.first, count.second});
  }
  for (const auto &[key, count] : counts) {
    const auto &[byName, file, effectiveOnly, index, name, external] = key;
    std::optional<CalleeRecord> record;
    if (!byName)
      record = CalleeRecord{file, effectiveOnly, index};
    result.direct.push_back({name, external, record, count});
  }
  return result;
}

// ADR-035: the processed include directives written in each analyzed file
// (`analyzed` maps each inclusion to its file), with the file Clang resolved
// as an analyzed file of the unit (`targets`: each one's entry) or, for a
// file outside the root, as the name written.
std::vector<std::vector<Include>>
includesOf(const SourceManager &sm, const std::vector<IncludeEvent> &events,
           const llvm::DenseMap<FileID, unsigned> &analyzed,
           const llvm::DenseMap<const FileEntry *, unsigned> &targets,
           const std::vector<const IndexedMain *> &indexes,
           const llvm::sys::fs::UniqueID &root) {
  std::vector<std::vector<Include>> result(indexes.size());
  for (const auto &event : events) {
    const auto [id, offset] = sm.getDecomposedLoc(event.hash);
    const auto file = analyzed.find(id);
    if (file == analyzed.end())
      continue;
    if (!event.file)
      throw std::logic_error("an unresolved include without an error");
    Include include{position(indexes[file->second]->bytes(), offset),
                    event.written};
    if (const auto target = targets.find(&event.file->getFileEntry());
        target != targets.end())
      include.target = target->second;
    else if (under(root, realPath(sm.getFileManager().getVirtualFileSystem(),
                                  absolutePath(sm.getFileManager(),
                                               event.file->getName()))))
      throw std::logic_error("an included file under the root was not read");
    result[file->second].push_back(std::move(include));
  }
  for (auto &includes : result) {
    llvm::sort(includes);
    includes.erase(std::unique(includes.begin(), includes.end()),
                   includes.end());
  }
  return result;
}

} // namespace

bool ProfileAnalysis::complete() const {
  return std::none_of(diagnostics.begin(), diagnostics.end(),
                      [](const auto &d) { return d.error; });
}

namespace {

// An error withholds E for the whole translation unit: of the main file and of
// every header it read.
void withhold(UnitAnalysis &unit, const IndexedMain &main,
              EffectiveUnavailable reason) {
  const auto withheld = [&](const IndexedMain &file) {
    FileEffects effects;
    effects.source.assign(file.index().functions.size(), {reason, {}, {}, {}});
    return effects;
  };
  static_cast<FileEffects &>(unit.result) = withheld(main);
  unit.result.headers.clear();
  for (const auto &header : *unit.headers)
    unit.result.headers.push_back(
        {header.path, header.sha256, withheld(*header.index)});
}

void analyzeTranslationUnit(
    const ProfileInput &input, const IndexedMain &main,
    const llvm::IntrusiveRefCntPtr<llvm::vfs::FileSystem> &fs,
    UnitAnalysis &unit) {
  auto &result = unit.result;
  llvm::sys::fs::UniqueID root;
  if (llvm::sys::fs::getUniqueID(input.root, root))
    throw std::runtime_error("cannot identify the root directory");
  // ADR-089: an entry left from another checkout is a wrong input of this unit.
  if (fs->setCurrentWorkingDirectory(input.directory)) {
    result.diagnostics.push_back(
        {ProfileDiagnosticCode::FrontendError, true,
         "cannot enter the compile directory " + input.directory, std::nullopt,
         std::nullopt});
    return withhold(unit, main, EffectiveUnavailable::FrontendError);
  }
  std::vector<std::string> rejections;
  auto invocation = createCompileInvocation(input, fs, rejections);
  if (!invocation) {
    for (auto &message : rejections)
      result.diagnostics.push_back({ProfileDiagnosticCode::UnsupportedCompilerFlag,
                                    true, std::move(message), std::nullopt,
                                    std::nullopt});
    return withhold(unit, main, EffectiveUnavailable::UnsupportedCompilerFlag);
  }

  UndefinedNames undefined;
  std::vector<RawFinding> rawFindings;
  std::vector<AttributeWarning> attributeWarnings;
  FrontendDiagnostics consumer(result.diagnostics, undefined, rawFindings,
                               attributeWarnings);
  CompilerInstance compiler;
  compiler.setInvocation(std::move(invocation));
  compiler.createDiagnostics(&consumer, /*ShouldOwnClient=*/false);
  // An unknown target or ABI in the command is a rejected argument.
  consumer.errorCode = ProfileDiagnosticCode::UnsupportedCompilerFlag;
  if (!compiler.createTarget())
    return withhold(unit, main, EffectiveUnavailable::UnsupportedCompilerFlag);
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
  pp.addPPCallbacks(readRecordCallbacks(result.read));
  Inclusions inclusions;
  std::vector<IncludeEvent> includeEvents;
  IncludedAt includedAt;
  pp.addPPCallbacks(std::make_unique<InclusionCallbacks>(
      sm, inclusions, includeEvents, includedAt));
  Expansions expansions;
  ExpansionTree tree(sm);
  SeenIdentifiers seenIdentifiers;
  CompiledText compiled(pp);
  pp.addPPCallbacks(std::make_unique<ExpansionCallbacks>(
      pp, expansions, tree, seenIdentifiers, compiled));
  DefinitionEvents definitionEvents;
  pp.addPPCallbacks(
      std::make_unique<DefinitionCallbacks>(pp, definitionEvents));
  pp.setTokenWatcher([&](const Token &token) {
    tree.token(token.getLocation());
    compiled.token(token);
    if (token.is(tok::identifier))
      seenIdentifiers.insert(sm.getSpellingLoc(token.getLocation()));
  });
  mapWarnings(compiler.getDiagnostics(), SourceLocation());
  pp.addPPCallbacks(
      std::make_unique<UndefinedPragmas>(compiler.getDiagnostics()));
  compiler.createASTContext();
  compiler.setASTConsumer(std::make_unique<ASTConsumer>());
  compiler.createSema(TU_Complete, nullptr);
  std::map<std::string, ReadHeader> headers;
  const auto readBack = [&] {
    result.dependencies = dependencies(sm);
    headers = readHeaders(sm, root, entry->getFileEntry());
    std::vector<UnitHeader> read;
    for (const auto &[path, header] : headers)
      read.push_back({path, header.sha256,
                      std::make_unique<IndexedMain>(header.bytes.str())});
    unit.headers = std::move(read);
  };
  unit.headers.reset();
  try {
    ParseAST(compiler.getSema());
    pp.EndSourceFile();
  } catch (...) {
    readBack();
    throw;
  }
  readBack();
  result.readsComplete = !consumer.mayMissReads;
  if (compiler.getDiagnostics().hasErrorOccurred())
    return withhold(unit, main,
                    consumer.missingHeader
                        ? EffectiveUnavailable::MissingHeader
                        : EffectiveUnavailable::FrontendError);

  // The analyzed files: the main file, which may include itself (ADR-083), and
  // the headers (ADR-024).
  auto mainInclusions = std::vector<FileID>{sm.getMainFileID()};
  if (const auto found = inclusions.find(&entry->getFileEntry());
      found != inclusions.end())
    for (const auto id : found->second)
      if (id != sm.getMainFileID())
        mainInclusions.push_back(id);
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
  for (const auto &header : *unit.headers)
    indexes.push_back(header.index.get());
  AnalyzedMacros macros(sm, analyzedIds, indexes, tree);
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
  const auto analyzedAt =
      [&](SourceLocation at) -> std::optional<FilePlace> {
    const auto found = analyzedIds.find(sm.getFileID(at));
    if (found == analyzedIds.end())
      return std::nullopt;
    const auto placed =
        position(indexes[found->second]->bytes(), sm.getFileOffset(at));
    return FilePlace{found->second, placed[0], placed[1]};
  };
  // ADR-107: a struct or a union is the entity of the S index at its keyword;
  // an enum is one where its keyword is not in a macro's replacement list.
  std::set<FilePlace> records;
  for (unsigned file = 0; file < indexes.size(); ++file)
    for (const auto &record : indexes[file]->index().records)
      records.insert({file, record.position[0], record.position[1]});
  const auto entityAt =
      [&](const TagDecl &definition) -> std::optional<FilePlace> {
    const auto keyword = sm.getSpellingLoc(definition.getBeginLoc());
    const auto at = analyzedAt(keyword);
    if (!at || (isa<EnumDecl>(definition) ? macros.body(keyword).has_value()
                                          : !records.count(*at)))
      return std::nullopt;
    return at;
  };
  const auto evidence =
      collectAstEvidence(ctx, isAnalyzed, std::move(groups),
                         {atBody, atInnermost}, input.registers, entityAt);
  for (const auto loc : evidence.unresolved) {
    ProfileDiagnostic diagnostic{
        ProfileDiagnosticCode::UnresolvedOrigin, false,
        "Clang did not establish the spelling origin of this point",
        std::nullopt, std::nullopt};
    locate(sm, loc, diagnostic);
    result.diagnostics.push_back(std::move(diagnostic));
  }
  auto uses = macros.uses(conditionals, analyzed, definitionEvents,
                          guardDefinitions(pp, analyzed));
  // Each analyzed file's entry: the main file, then the headers in order.
  llvm::DenseMap<const FileEntry *, unsigned> targets{
      {&entry->getFileEntry(), 0}};
  unsigned target = 1;
  for (const auto &[path, header] : headers)
    targets.try_emplace(header.file, target++);
  auto includes =
      includesOf(sm, includeEvents, analyzedIds, targets, indexes, root);
  DecidingAttributes decidingAttributes;
  std::vector<const FunctionDecl *> definitions;
  for (const auto &function : evidence.functions)
    definitions.push_back(function.definition);
  const auto compiledFunctions = compiled.functions(definitions);
  const auto compiledVariables = compiled.variables(evidence.variables);
  const Observed observed{ctx,        evidence,          conditionals,
                          expansions, undefined,         analyzedAt,
                          includedAt, attributeWarnings, decidingAttributes,
                          seenIdentifiers, compiledFunctions,
                          compiledVariables};
  std::vector<std::optional<CalleeRecord>> placed(evidence.functions.size());
  static_cast<FileEffects &>(result) =
      fileEffects(observed, main, mainInclusions, 0, placed,
                  result.diagnostics);
  result.macros = std::move(uses[0]);
  result.includes = std::move(includes[0]);
  std::size_t next = 1;
  for (const auto &[path, header] : headers) {
    result.headers.push_back(
        {path, header.sha256,
         fileEffects(observed, *indexes[next], *analyzed[next],
                     static_cast<unsigned>(next), placed,
                     result.diagnostics)});
    result.headers.back().effects.macros = std::move(uses[next]);
    result.headers.back().effects.includes = std::move(includes[next]);
    ++next;
  }
  // ADR-092: one warning for each attribute that made a judgement unknown.
  for (const auto &[at, attribute] : decidingAttributes) {
    ProfileDiagnostic diagnostic{
        ProfileDiagnosticCode::IgnoredAttribute, false,
        "Clang does not know or ignores " +
            (attribute.empty() ? std::string("an attribute")
                               : "the attribute `" + attribute + "`") +
            ": whether the function is an interrupt handler is unknown",
        std::nullopt, std::nullopt};
    locate(sm, SourceLocation::getFromRawEncoding(at), diagnostic);
    result.diagnostics.push_back(std::move(diagnostic));
  }
  // ADR-046: every placed definition's calls, now that each has its record.
  llvm::DenseMap<const FunctionDecl *, std::size_t> evidenceOf;
  for (std::size_t i = 0; i < evidence.functions.size(); ++i)
    evidenceOf.try_emplace(evidence.functions[i].definition, i);
  std::map<std::tuple<unsigned, bool, unsigned>,
           std::vector<const FunctionEvidence *>>
      readingsOf;
  for (std::size_t i = 0; i < evidence.functions.size(); ++i)
    if (const auto &record = placed[i])
      readingsOf[record->key()].push_back(&evidence.functions[i]);
  const auto effects = [&](unsigned file) -> FileEffects & {
    return file == 0 ? static_cast<FileEffects &>(result)
                     : result.headers[file - 1].effects;
  };
  const auto effect = [&](unsigned file, bool effectiveOnly,
                          unsigned index) -> FunctionEffect & {
    if (effectiveOnly)
      return effects(file).effectiveOnly[index];
    return effects(file).source[index];
  };
  for (const auto &[key, readings] : readingsOf) {
    const auto &[file, effectiveOnly, index] = key;
    effect(file, effectiveOnly, index).calls =
        callsOf(readings, evidenceOf, placed, sm, ctx.getLangOpts(),
                indexes[file]->bytes(), *analyzed[file]);
  }
  // ADR-069: the reported warnings of the rules' set, in the analyzed file
  // of their expansion location (one elsewhere is not a finding of ours), with
  // the placed definition that contains them.
  std::vector<std::set<RuleFinding>> found(analyzed.size());
  for (const auto &raw : rawFindings) {
    const auto at = sm.getExpansionLoc(raw.at);
    if (at.isInvalid())
      continue;
    const auto id = sm.getFileID(at);
    const auto file = analyzedIds.find(id);
    if (file == analyzedIds.end())
      continue;
    const auto offset = sm.getFileOffset(at);
    std::optional<CalleeRecord> within;
    for (std::size_t i = 0; i < evidence.functions.size() && !within; ++i) {
      if (!placed[i] || placed[i]->file != file->second)
        continue;
      const auto &definition = *evidence.functions[i].definition;
      const auto begin = sm.getExpansionLoc(definition.getBeginLoc());
      const auto end = sm.getExpansionRange(definition.getEndLoc()).getEnd();
      if (sm.getFileID(begin) == id && sm.getFileID(end) == id &&
          sm.getFileOffset(begin) <= offset && offset <= sm.getFileOffset(end))
        within = placed[i];
    }
    found[file->second].insert(
        {raw.option, raw.message,
         position(indexes[file->second]->bytes(), offset),
         outermostMacro(sm, ctx.getLangOpts(), *analyzed[file->second], raw.at),
         within});
  }
  result.findings.emplace(found[0].begin(), found[0].end());
  for (std::size_t file = 1; file < found.size(); ++file)
    result.headers[file - 1].effects.findings.emplace(found[file].begin(),
                                                      found[file].end());
  // ADR-055, ADR-085: each analyzed file's references, from its placed
  // definitions' bodies and the initializers written in it.
  std::vector<std::set<FileReference>> references(analyzed.size());
  using VariablePositions =
      std::map<std::tuple<std::string, bool, std::optional<unsigned>,
                          VariableUse>,
               std::set<VariablePosition>>;
  std::vector<VariablePositions> initializers(analyzed.size());
  const auto fileOf = [&](const Decl *decl) -> std::optional<unsigned> {
    if (!decl)
      return std::nullopt;
    const auto found =
        analyzedIds.find(sm.getFileID(sm.getExpansionLoc(decl->getLocation())));
    if (found == analyzedIds.end())
      return std::nullopt;
    return found->second;
  };
  const auto add = [&](unsigned file, const FunctionDecl &symbol,
                       FileReferenceUse use) {
    references[file].insert({symbol.getNameAsString(), use,
                             symbol.isExternallyVisible(),
                             fileOf(symbol.getDefinition())});
  };
  const auto variablesOf = [&](unsigned file, const SymbolReferences &code,
                               VariablePositions &into) {
    for (const auto &[variable, use, at] : code.variables)
      into[{variable->getNameAsString(), variable->isExternallyVisible(),
            fileOf(variableDefinition(*variable, ctx)), use}]
          .insert(variablePosition(observed, file, at));
  };
  const auto variableRecords = [](const VariablePositions &variables) {
    std::vector<VariableReferenceRecord> records;
    for (const auto &[key, at] : variables) {
      const auto &[name, externalLinkage, definition, use] = key;
      records.push_back(
          {name, externalLinkage, definition, use, {at.begin(), at.end()}});
    }
    return records;
  };
  for (const auto &[key, readings] : readingsOf) {
    const auto &[file, effectiveOnly, index] = key;
    VariablePositions variables;
    for (const auto *fn : readings) {
      for (const auto *callee : fn->calls)
        add(file, *callee, FileReferenceUse::Call);
      for (const auto *named : fn->references.addresses)
        add(file, *named, FileReferenceUse::Address);
      variablesOf(file, fn->references, variables);
    }
    effect(file, effectiveOnly, index).variables = variableRecords(variables);
  }
  for (const auto &initializer : evidence.initializers) {
    const auto file = fileOf(initializer.variable);
    if (!file)
      continue;
    for (const auto *named : initializer.references.addresses)
      add(*file, *named, FileReferenceUse::Address);
    variablesOf(*file, initializer.references, initializers[*file]);
  }
  // ADR-105.
  std::vector<std::set<VariableDeclaration>> declarations(analyzed.size());
  for (const auto *var : evidence.externs)
    if (const auto file = fileOf(var))
      declarations[*file].insert(
          {var->getNameAsString(), fileOf(variableDefinition(*var, ctx))});
  for (unsigned file = 0; file < references.size(); ++file) {
    auto &into = effects(file);
    into.declarations.emplace(declarations[file].begin(),
                              declarations[file].end());
    into.references.emplace(references[file].begin(), references[file].end());
    into.initializers = variableRecords(initializers[file]);
  }
}

} // namespace

ProfileAnalysis
containingInternalError(const IndexedMain &main,
                        llvm::function_ref<void(UnitAnalysis &)> analyze) {
  UnitAnalysis unit;
  const auto contain = [&](std::string message) {
    if (!unit.headers)
      throw;
    unit.result.diagnostics.assign(1, {ProfileDiagnosticCode::InternalError,
                                       true, std::move(message), std::nullopt,
                                       std::nullopt});
    withhold(unit, main, EffectiveUnavailable::InternalError);
  };
  try {
    analyze(unit);
  } catch (const std::exception &error) {
    contain(error.what());
  } catch (...) {
    contain("unknown exception");
  }
  return std::move(unit.result);
}

ProfileAnalysis analyzeProfile(const ProfileInput &input,
                               const IndexedMain &main) {
  const auto fs =
      llvm::makeIntrusiveRefCnt<RecordingFileSystem>(analysisFileSystem());
  return containingInternalError(main, [&](UnitAnalysis &unit) {
    analyzeTranslationUnit(input, main, fs, unit);
    fs->complete(unit.result.read, input.root, input.path, main.bytes());
  });
}

} // namespace lcm
