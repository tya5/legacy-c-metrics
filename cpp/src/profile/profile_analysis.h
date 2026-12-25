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
// never executed.
struct ProfileInput {
  std::string path;
  std::string directory;
  std::vector<std::string> arguments;
  std::vector<std::string> systemIncludes;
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

// ADR-020: where the definition's name token and body braces are written in
// the main file, positions as in the S index. Absent when any of them comes
// from a macro expansion; such a definition is not identified across profiles.
struct WrittenDefinition {
  Position name;
  Position bodyOpen;
  Position bodyClose;
};

struct EffectiveOnlyFunction {
  std::string name;
  SourceRange range; // In the main file, positions as in the S index.
  std::optional<WrittenDefinition> written;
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

struct ProfileAnalysis {
  std::vector<ProfileDiagnostic> diagnostics;
  std::vector<ProfileDependency> dependencies; // Sorted by path.
  std::vector<EffectiveValue> source; // Aligned with the S function index.
  std::vector<EffectiveOnlyFunction> effectiveOnly;
  // M_UNRESOLVED_EXPANSION_COUNT: macro expansions while lexing the main file
  // whose expansion range the SourceManager cannot map back to a file
  // location. Absent when an error withheld E.
  std::optional<int64_t> unresolvedExpansions;

  bool complete() const;
};

// Analyse `main` (the bytes already read from input.path for S/P) under the
// compile command with Clang reading headers from the real filesystem.
ProfileAnalysis analyzeProfile(const ProfileInput &input,
                               const IndexedMain &main);

} // namespace lcm
#endif
