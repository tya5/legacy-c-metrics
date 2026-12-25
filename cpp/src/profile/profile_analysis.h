#ifndef LCM_PROFILE_PROFILE_ANALYSIS_H
#define LCM_PROFILE_PROFILE_ANALYSIS_H

#include "source_index/source_index.h"

#include <cstdint>
#include <optional>
#include <string>
#include <utility>
#include <variant>
#include <vector>

namespace lcm {

class IndexedMain;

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
};

// ADR-006/ADR-016 reasons why one function has no E value in this profile.
enum class EffectiveUnavailable {
  NotApplicable,
  UnmatchedFunction,
  UnresolvedEffectiveStructure,
  MissingHeader,
  UnsupportedCompilerFlag,
  FrontendError,
};

using EffectiveValue = std::variant<EffectiveCounts, EffectiveUnavailable>;

// E of one S function in this profile.
struct SourceEffect {
  EffectiveValue value;
  // ADR-022: the Clang name of the corresponding E function; absent when no
  // E function corresponds.
  std::optional<std::string> name;
};

// ADR-022: where the body braces are written in the analyzed file (the main
// file or a header), positions as in that file's S index. Absent when either comes from a macro expansion; such a
// definition is not identified across profiles.
struct WrittenBraces {
  Position open;
  Position close;
};

struct EffectiveOnlyFunction {
  std::string name;
  SourceRange range; // In the analyzed file, positions as in its S index.
  std::optional<WrittenBraces> braces;
  EffectiveValue value;
};

enum class ProfileDiagnosticCode {
  MissingHeader,
  UnsupportedCompilerFlag,
  FrontendError,
  UnresolvedOrigin,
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

// E of the functions written in one analyzed file in this translation unit.
struct FileEffects {
  std::vector<SourceEffect> source; // Aligned with the file's S index.
  std::vector<EffectiveOnlyFunction> effectiveOnly;
  // M_UNRESOLVED_EXPANSION_COUNT: macro expansions while lexing the file
  // whose expansion range the SourceManager cannot map back to a file
  // location. Absent when an error withheld E.
  std::optional<int64_t> unresolvedExpansions;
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

  bool complete() const;
};

// Analyse `main` (the bytes already read from input.path for S/P) under the
// compile command with Clang reading headers from the real filesystem. Each
// header's S index is computed from the bytes Clang read.
ProfileAnalysis analyzeProfile(const ProfileInput &input,
                               const IndexedMain &main);

} // namespace lcm
#endif
