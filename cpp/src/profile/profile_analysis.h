#ifndef LCM_PROFILE_PROFILE_ANALYSIS_H
#define LCM_PROFILE_PROFILE_ANALYSIS_H

#include "effective_ast/evaluation.h"
#include "effective_ast/interrupts.h"
#include "effective_ast/records.h"
#include "function_correspondence/correspondence.h"
#include "profile/read_record.h"
#include "source_index/source_index.h"

#include "llvm/ADT/STLFunctionalExtras.h"

#include <array>
#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <tuple>
#include <utility>
#include <variant>
#include <vector>

namespace lcm {

// One translation unit of one build profile (ADR-016). `path` is the main
// file; `arguments` is the full compile command, argv[0] included, which is
// never executed. The files the unit reads under `root` are its headers
// (ADR-024).
struct ProfileInput {
  std::string path;
  std::string directory;
  std::vector<std::string> arguments;
  std::vector<std::string> systemIncludes;
  std::string root;
  RegisterPatterns registers; // ADR-071.
};

// ADR-065: the accesses of one function at one position with the same kind,
// flags, register rule and pattern (ADR-071) and macro. `position` is where the
// target expression starts (expansion location; an access from an #include in
// the body is at that directive's `#`) in the function's file; `macro` names
// the outermost macro expansion the target comes from.
struct AccessRecord {
  Position position;
  AccessKind kind;
  bool isVolatile;
  std::optional<RegisterMatch> registerMatch; // ADR-071; none: no register.
  std::optional<std::string> macro;
  int64_t count;
  bool operator==(const AccessRecord &other) const {
    return std::tie(position, kind, isVolatile, registerMatch, macro, count) ==
           std::tie(other.position, other.kind, other.isVolatile,
                    other.registerMatch, other.macro, other.count);
  }
};

// ADR-002 per-function E counts. `total` is the sum of the four origins;
// `conditionalActive` is a separate count and never part of `total`.
// MACRO_TRACE_COVERAGE is macroBody / (macroBody + unresolvedMacro), null
// when that denominator is 0: points of other origins are not in it.
struct EffectiveCounts {
  int64_t total;
  int64_t source;
  int64_t macroBody;
  int64_t builtinOrGenerated;
  int64_t unresolved;
  int64_t conditionalActive;
  int64_t unresolvedMacro; // Unresolved points located in a macro expansion.
  int64_t statements;      // ADR-030 STATEMENT_COUNT.
  int64_t cognitive;       // ADR-039 COGNITIVE_COMPLEXITY.
  int64_t nesting;         // ADR-041 NESTING_DEPTH.
  int64_t mutations;       // ADR-044 STATE_MUTATION_COUNT.
  int64_t dereferences;    // ADR-044 POINTER_DEREFERENCE_COUNT.
  int64_t globalAccesses;  // ADR-044 GLOBAL_ACCESS_COUNT.
  int64_t continuations;   // ADR-043 CONTINUATION_COUNT.
  int64_t locals;          // ADR-049 LOCAL_VARIABLE_COUNT.
  int64_t exitPoints;      // ADR-061 EXIT_POINT_COUNT.
  int64_t bitwise;         // ADR-064 BITWISE_EXPRESSION_COUNT.
  int64_t volatileAccesses; // ADR-065 VOLATILE_ACCESS_COUNT.
  int64_t registerAccesses; // ADR-065 REGISTER_ACCESS_COUNT.
  // ADR-065: sorted by position, kind, the flags and the macro.
  std::vector<AccessRecord> accesses;
};

// ADR-006/ADR-016 reasons why one function has no E value in this profile.
enum class EffectiveUnavailable {
  NotApplicable,
  UnmatchedFunction,
  UnresolvedEffectiveStructure,
  MissingHeader,
  UnsupportedCompilerFlag,
  FrontendError,
  // ADR-083: the unit read the definition several times, with different values.
  InclusionDependent,
  InternalError, // ADR-089: an error of lcm's own in the unit.
};

using EffectiveValue = std::variant<EffectiveCounts, EffectiveUnavailable>;

// ADR-026: a function's points attributed to one macro definition of an
// analyzed file. `file` is that file in this translation unit (0: the main
// file, i + 1: headers[i]); `definition` indexes its S index's macros.
struct MacroContribution {
  unsigned file;
  unsigned definition;
  // macro_replacement points spelled in its replacement list.
  int64_t resolved;
  // Unresolved points whose innermost expansion is one of its expansions.
  int64_t unresolved;
  // ADR-030: statements and operator expressions spelled in its list.
  int64_t statements;
  int64_t expressions;
  // ADR-043: return, break, continue and goto statements.
  int64_t continuations;
  bool operator==(const MacroContribution &other) const {
    return std::tie(file, definition, resolved, unresolved, statements,
                    expressions, continuations) ==
           std::tie(other.file, other.definition, other.resolved,
                    other.unresolved, other.statements, other.expressions,
                    other.continuations);
  }
};

// Where a macro name token is written: (analyzed file as above, byte offset).
using MacroPosition = std::pair<unsigned, unsigned>;

// ADR-026: a definition (its index in the file's S index macros) and where an
// invocation's name token is written.
struct MacroReference {
  unsigned definition;
  MacroPosition at;
  bool operator<(const MacroReference &other) const {
    return std::tie(definition, at) < std::tie(other.definition, other.at);
  }
  bool operator==(const MacroReference &other) const {
    return definition == other.definition && at == other.at;
  }
};

// ADR-029: one expansion at a source call position: the final tokens it
// produced, the tokens written for the call and its nesting depth. ADR-032:
// whether an argument for a parameter the definition expands twice or more is
// written with an assignment, `++`, `--` or a call.
struct MacroExpansion {
  unsigned definition;
  MacroPosition at;
  uint64_t produced;
  unsigned written;
  unsigned depth;
  bool sideEffect;
  auto key() const {
    return std::tie(definition, at, produced, written, depth, sideEffect);
  }
  bool operator<(const MacroExpansion &other) const {
    return key() < other.key();
  }
  bool operator==(const MacroExpansion &other) const {
    return key() == other.key();
  }
};

// ADR-026: what the translation unit did with one file's macro definitions.
struct MacroUses {
  // The definitions in an arm this unit skipped in every inclusion, ascending.
  std::vector<unsigned> skipped;
  // The distinct invocations Clang expanded with each definition, sorted.
  std::vector<MacroReference> references;
  // Those whose expansion range does not map back to one file.
  std::vector<MacroReference> unresolvedExpansions;
  // ADR-029: the expansions at source call positions, sorted and distinct
  // (one position appears more than once only when its expansions differ).
  std::vector<MacroExpansion> expansions;
  // ADR-032: the definitions that replaced a different active definition of
  // the same name (the -Wmacro-redefined cases), ascending.
  std::vector<unsigned> redefined;
  // ADR-032: the definitions Clang found when `defined`, #ifdef, #ifndef,
  // #elifdef or #elifndef tested their name, and the definitions of the
  // file's include guard, ascending.
  std::vector<unsigned> tested;
};

// ADR-035: one #include/#include_next directive written in an analyzed
// file and processed by the unit: where its `#` is, and the file Clang
// resolved, as an analyzed file of the unit (0: the main file, i + 1:
// headers[i]) or, outside the root, as the name written with its delimiters.
struct Include {
  Position position;
  std::variant<unsigned, std::string> target;
  bool operator<(const Include &other) const {
    return std::tie(position, target) < std::tie(other.position, other.target);
  }
  bool operator==(const Include &other) const {
    return position == other.position && target == other.target;
  }
};

// ADR-046: a function record of an analyzed file of the unit (0: the main
// file, i + 1: headers[i]): its S index, or its position in the file's
// effective-only definitions.
struct CalleeRecord {
  unsigned file;
  bool effectiveOnly;
  unsigned index;
  auto key() const { return std::tie(file, effectiveOnly, index); }
};

// ADR-046: the calls of one function to one callee. A callee defined in an
// analyzed file of this unit is that record (a call binds to the definition
// in the caller's own unit); any other is its name, with whether it has
// external linkage (the profile decides which definition such a name is).
struct DirectCalls {
  std::string name;
  bool externalLinkage;
  std::optional<CalleeRecord> record;
  int64_t count;
};

// ADR-069: where direct calls of one callee are written, in the function's
// file: the beginning of the call's expansion (a call from a `#include` in the
// body is at that directive), and the outermost macro written in that file that
// produced it.
struct CallSite {
  std::string name; // The callee's Clang name.
  Position position;
  std::optional<std::string> macro;
  // How many calls these are (one expansion may call twice), over all the
  // times the unit read the function and in the reading with the most of them
  // (ADR-083).
  int64_t count = 0;
  int64_t inclusionMax = 0;
};

// ADR-046: what one compiled function calls, over all the times the unit read
// it (ADR-083).
struct FunctionCalls {
  // One entry per distinct callee, by record then name.
  std::vector<DirectCalls> direct;
  // Calls whose callee is no function declaration.
  int64_t indirect;
  // ADR-069: the places of the direct calls, sorted by position, name and
  // macro; Clang's `__builtin_` functions are among them (unlike `direct`).
  std::vector<CallSite> sites;
};

// ADR-069: one Clang warning of the rules' set, where it is reported: in the
// analyzed file that holds its expansion location, with the function whose
// definition contains it.
struct RuleFinding {
  std::string option; // `-Wformat-security`, ...
  std::string message;
  Position position;
  std::optional<std::string> macro;
  // The record of the function in this file; absent outside a function.
  std::optional<CalleeRecord> function;
  auto key() const {
    return std::tuple(position, option, message, macro,
                      function ? std::optional(function->key())
                               : std::nullopt);
  }
  bool operator<(const RuleFinding &other) const { return key() < other.key(); }
  bool operator==(const RuleFinding &other) const {
    return key() == other.key();
  }
};

// What Clang says of an E definition, whatever its E.
struct ClangDefinition {
  std::string name; // ADR-022.
  // ADR-051: Clang gives the definition no external linkage.
  bool internalLinkage;
  Interrupt interrupt; // ADR-068.
  bool operator==(const ClangDefinition &other) const {
    return name == other.name && internalLinkage == other.internalLinkage &&
           interrupt == other.interrupt;
  }
};

// ADR-109: where a name of a variable is to be read: `at` is the (analyzed file
// as below, line) of the name or, for a name that comes from a replacement list
// or `##`, of the macro name written in a file whose expansion gives it, then
// those of the #include directives that lead there, as far as the file of the
// code or the main file; a place in a file that is not analyzed is left out.
// `macro` is that macro, if the first place is not such a directive.
struct VariablePosition {
  std::vector<std::pair<unsigned, unsigned>> at;
  std::optional<std::string> macro;
  bool operator<(const VariablePosition &other) const {
    return std::tie(at, macro) < std::tie(other.at, other.macro);
  }
  bool operator==(const VariablePosition &other) const {
    return std::tie(at, macro) == std::tie(other.at, other.macro);
  }
};

// ADR-085: one distinct way some code uses a file-scope variable: its name,
// whether it has external linkage, the analyzed file of this unit (0: the main
// file, i + 1: headers[i]) that holds its definition (a tentative one
// included; none: the profile decides by name), and the use; with where the
// code uses it so, sorted and distinct.
struct VariableReferenceRecord {
  std::string name;
  bool externalLinkage;
  std::optional<unsigned> definition;
  VariableUse use;
  std::vector<VariablePosition> positions;
  auto key() const {
    return std::tie(name, externalLinkage, definition, use, positions);
  }
  bool operator<(const VariableReferenceRecord &other) const {
    return key() < other.key();
  }
  bool operator==(const VariableReferenceRecord &other) const {
    return key() == other.key();
  }
};

// What the unit gives one function: usually from one E definition, from several
// when it read the file that many times (ADR-083). Empty lists and no calls when
// no E function corresponds.
struct FunctionEffect {
  // Of every reading: the first unavailability, else the value they agree on,
  // else InclusionDependent.
  EffectiveValue value;
  // The distinct ones, in reading order.
  std::vector<ClangDefinition> definitions;
  // ADR-026: the distinct contributions of the readings that have an E.
  std::vector<std::vector<MacroContribution>> macros;
  std::optional<FunctionCalls> calls; // ADR-046.
  // ADR-085: of every reading, whatever its E, sorted and distinct.
  std::vector<VariableReferenceRecord> variables;
  // ADR-119: the fingerprints of every reading, sorted and distinct.
  std::vector<std::string> compiled;
};

struct EffectiveOnlyFunction : FunctionEffect {
  SourceRange range; // In the analyzed file, positions as in its S index.
  // Absent when either brace comes from a macro expansion; such a definition is
  // not identified across profiles.
  std::optional<WrittenBraces> braces;
};

enum class ProfileDiagnosticCode {
  MissingHeader,
  UnsupportedCompilerFlag,
  FrontendError,
  UnresolvedOrigin,
  InclusionDependent, // ADR-083.
  InternalError,      // ADR-089.
  IgnoredAttribute,   // ADR-092.
};

struct ProfileDiagnostic {
  ProfileDiagnosticCode code;
  bool error; // Otherwise a warning; only errors withhold E.
  std::string message;
  std::optional<std::string> path;
  std::optional<std::pair<unsigned, unsigned>> position; // line, column
};

struct ProfileDependency {
  std::string path;   // Absolute, lexically normalized, native separators.
  std::string sha256; // Lowercase hex.
};

// ADR-051, ADR-085: a file-scope variable definition, by its name and where
// the name is written in the file; a unit has one of a name.
struct VariableDefinition {
  std::string name;
  Position position;
  bool internalLinkage;
  // Of the variable's type, an array's by its elements.
  bool isConst;
  bool isVolatile;
  // It has the attribute `used`, `retain` or `weak`.
  bool kept;
  // ADR-095: the outermost macro whose expansion the name comes from.
  std::optional<std::string> macro;
  // ADR-119: the fingerprints of every reading, sorted and distinct.
  std::vector<std::string> compiled;
};

// ADR-105: a variable a file declares: its name and the analyzed file of this
// unit that holds its definition, as in VariableReferenceRecord.
struct VariableDeclaration {
  std::string name;
  std::optional<unsigned> definition;
  bool operator<(const VariableDeclaration &other) const {
    return std::tie(name, definition) < std::tie(other.name, other.definition);
  }
};

// ADR-062: a member (where its name is spelled, or the nested record's
// keyword for an anonymous member) and the definition its type reaches (where
// its keyword is spelled).
struct MemberTarget {
  FilePlace member;
  FilePlace target;
  auto key() const { return std::tie(member, target); }
  bool operator<(const MemberTarget &other) const {
    return key() < other.key();
  }
  bool operator==(const MemberTarget &other) const {
    return key() == other.key();
  }
};

// ADR-064: the integer declarations written in a file, and those among them
// whose written type has a fixed-width name in its typedef chain.
struct TypeDeclarations {
  int64_t integers;
  int64_t fixedWidth;
};

// ADR-059: a struct/union definition Clang read in an analyzed file: where
// its keyword is spelled, and the E shape of its members.
struct RecordEffect {
  Position position;
  int64_t members;
  int64_t pointers;
  int64_t dimensions;
  int64_t nesting;
  int64_t bitFields; // ADR-064.
  RecordLayout layout; // ADR-080.
  // ADR-062: its members whose type reaches a definition, both in analyzed
  // files, sorted.
  std::vector<MemberTarget> targets;
  auto key() const {
    return std::tie(position, members, pointers, dimensions, nesting, bitFields,
                    layout, targets);
  }
  bool operator<(const RecordEffect &other) const { return key() < other.key(); }
  bool operator==(const RecordEffect &other) const {
    return key() == other.key();
  }
};

// ADR-107: an enum definition Clang read in an analyzed file: where its
// keyword is written, and what it is.
struct EnumEffect {
  Position position;
  std::optional<std::string> name;
  int64_t sizeBits;
  bool isSigned;
  std::vector<EnumConstant> constants;
};

// ADR-055: one distinct reference of the code written in an analyzed file
// (its functions' bodies and its file-scope initializers) to a function: its
// name, how it is used, whether it has external linkage, and the analyzed file
// of this unit (0: the main file, i + 1: headers[i]) that holds its
// definition; none: the profile decides by name.
enum class FileReferenceUse { Call, Address };

struct FileReference {
  std::string name;
  FileReferenceUse use;
  bool externalLinkage;
  std::optional<unsigned> definition;
  auto key() const {
    return std::tie(name, use, externalLinkage, definition);
  }
  bool operator<(const FileReference &other) const {
    return key() < other.key();
  }
  bool operator==(const FileReference &other) const {
    return key() == other.key();
  }
};

// E of the functions written in one analyzed file in this translation unit.
struct FileEffects {
  std::vector<FunctionEffect> source; // Aligned with the file's S index.
  std::vector<EffectiveOnlyFunction> effectiveOnly;
  // M_UNRESOLVED_EXPANSION_COUNT: macro expansions while lexing the file
  // whose expansion range the SourceManager cannot map back to a file
  // location. Absent when an error withheld E.
  std::optional<int64_t> unresolvedExpansions;
  // Absent when an error withheld E.
  std::optional<MacroUses> macros;
  // ADR-027: the file's conditional arms (indexes into its S index `arms`)
  // this unit selected in some inclusion. Absent when an error withheld E.
  std::optional<std::vector<unsigned>> selectedArms;
  // ADR-102: the runs [begin, end) of the file's S index `identifiers` that no
  // inclusion gave the parser, neither as a token nor as the name of an
  // expanded macro. Absent when an error withheld E.
  std::optional<std::vector<std::pair<uint32_t, uint32_t>>> unseenIdentifiers;
  // ADR-027: the identifiers written in the file's #if/#elif expressions
  // that Clang evaluated as 0 (the -Wundef set), sorted. Absent when an error
  // withheld E.
  std::optional<std::vector<std::string>> undefinedMacros;
  // ADR-035: the include directives written in the file that the unit
  // processed, sorted and distinct. Absent when an error withheld E.
  std::optional<std::vector<Include>> includes;
  // ADR-051, ADR-085: the file-scope variable definitions written in the
  // file, sorted and distinct. Absent when an error withheld E.
  std::optional<std::vector<VariableDefinition>> variables;
  // ADR-105: the variables with external linkage that a declaration written
  // in the file (at the expansion location of the name) declares without
  // defining them, sorted and distinct. Absent when an error withheld E.
  std::optional<std::vector<VariableDeclaration>> declarations;
  // ADR-055: the file's references to functions, sorted and distinct. Absent
  // when an error withheld E.
  std::optional<std::vector<FileReference>> references;
  // ADR-085: those of the file-scope variables' initializers written in the
  // file, sorted and distinct. Absent when an error withheld E.
  std::optional<std::vector<VariableReferenceRecord>> initializers;
  // ADR-059: the definitions Clang read whose keyword is spelled in the file,
  // sorted and distinct. Absent when an error withheld E.
  std::optional<std::vector<RecordEffect>> records;
  // ADR-107: the enum definitions Clang read whose keyword is written in the
  // file, sorted and distinct. Absent when an error withheld E.
  std::optional<std::vector<EnumEffect>> enums;
  // ADR-064. Absent when an error withheld E.
  std::optional<TypeDeclarations> typeDeclarations;
  // ADR-069: the Clang warnings of the rules' set reported in the file,
  // sorted and distinct. Absent when an error withheld E.
  std::optional<std::vector<RuleFinding>> findings;
};

// ADR-024: a file under the root that the translation unit read, other than
// its main file, with the E of the functions written in it.
struct HeaderAnalysis {
  std::string path;   // Real path (symlinks resolved), native separators.
  std::string sha256; // Lowercase hex of the bytes Clang read.
  FileEffects effects;
};

// The main file's effects, and those of every header under the root.
struct ProfileAnalysis : FileEffects {
  std::vector<ProfileDiagnostic> diagnostics;
  std::vector<ProfileDependency> dependencies; // Sorted by path.
  std::vector<HeaderAnalysis> headers;         // Sorted by path.
  ReadRecord read;                             // ADR-056.
  // ADR-093: every file the unit reads is among those it recorded. True only
  // after the parse ran to its end without a fatal diagnostic or an error of
  // the lexer or the preprocessor.
  bool readsComplete = false;

  bool complete() const;
};

// A header the unit read, with its S index from the bytes Clang read.
struct UnitHeader {
  std::string path;   // As HeaderAnalysis::path.
  std::string sha256; // Lowercase hex.
  std::unique_ptr<const IndexedMain> index;
};

// ADR-089: a translation unit while it is analyzed.
struct UnitAnalysis {
  ProfileAnalysis result;
  // The headers read, sorted by path; none while they are not known: from the
  // start of the parse until they are read back from it.
  std::optional<std::vector<UnitHeader>> headers{std::in_place};
};

// ADR-089: `unit`'s result once `analyze` has filled it. An exception out of
// `analyze` is an error of lcm's own: it withholds E of the main file and of
// every header read, and nothing else `analyze` gave is used. It leaves this
// function only where the headers read are not known.
ProfileAnalysis
containingInternalError(const IndexedMain &main,
                        llvm::function_ref<void(UnitAnalysis &)> analyze);

// Analyse `main` (the bytes already read from input.path for S/P) under the
// compile command with Clang reading headers from the real filesystem. Each
// header's S index is computed from the bytes Clang read. The result records
// every file-system question the engine asked (ADR-056).
ProfileAnalysis analyzeProfile(const ProfileInput &input,
                               const IndexedMain &main);

} // namespace lcm
#endif
