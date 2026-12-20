#ifndef LCM_PROFILE_REPLAY_EVIDENCE_H
#define LCM_PROFILE_REPLAY_EVIDENCE_H

#include "preprocessor/replay_settings.h"

#include <cstdint>
#include <optional>
#include <string>
#include <vector>

namespace clang {
class ASTContext;
class Preprocessor;
} // namespace clang

namespace lcm {

inline constexpr std::uint64_t replaySourceDateEpoch = 946782245;

struct ReplayPhysicalPoint {
  std::string path;
  unsigned byteOffset; // Zero-based offset in the physical VFS buffer.
};

struct ReplayLocations {
  std::optional<ReplayPhysicalPoint> spelling;
  std::optional<ReplayPhysicalPoint> expansion;
};

enum class ReplayLookupKind { Include, HasInclude };

// Directive token identity, not the effective search start (Clang can fall
// back to ordinary search). Probe callbacks do not identify their operator.
enum class ReplayLookupForm { Include, IncludeNext, Unknown };

// Classifies the lookup name reported by Clang, not a parser for OS paths or
// a decision about what the VFS may access. More than one flag can apply.
struct ReplayLookupPath {
  bool rooted;
  bool drivePrefixed;
  bool uncLike;
  bool backslash;
  bool parentComponent;
};

struct ReplayLookup {
  ReplayLookupKind kind;
  ReplayLookupForm form;
  std::string lookupName; // Expanded name as reported by the callback.
  bool angled;
  std::optional<ReplayPhysicalPoint> directive; // The '#', for Include only.
  ReplayLocations operand;
  // FileEntry name when lookup succeeded; not a claim that the file was
  // entered, or that this spelling is a canonical key.
  std::optional<std::string> resolvedPath;
  ReplayLookupPath path;
};

// Observed builtin expansion entry, not a completed probe; the operand can
// fail and no safe join to a HasInclude callback is available.
enum class ReplayProbeBuiltin { HasInclude, HasIncludeNext };
enum class ReplayTimeBuiltin { Date, Time, Timestamp };
enum class ReplayFileBuiltin { File, FileName, BaseFile };

template <typename Kind> struct ReplayBuiltinUse {
  Kind kind;
  ReplayLocations invocation;
};

// GNU C17 source-location expressions, distinct from the PP FILE macros.
enum class ReplaySourceLocationBuiltin { File, FileName };

enum class ReplaySourceLocationWalk { NotRun, Interrupted, VisitedRetainedAst };

struct ReplaySourceLocationEvidence {
  bool tokenWatcherInstalled = false;
  ReplaySourceLocationWalk astWalk = ReplaySourceLocationWalk::NotRun;
  // Independent collections: do not join by location or order. Token evidence
  // is a candidate only; an AST node proves construction, not evaluation.
  // Neither an empty stream nor a finished walk proves absence or eligibility.
  std::vector<ReplayBuiltinUse<ReplaySourceLocationBuiltin>> tokenCandidates;
  std::vector<ReplayBuiltinUse<ReplaySourceLocationBuiltin>> astExpressions;
};

// The introducer only, not a handler name, dispatch, effect or lookup result.
enum class ReplayPragmaIntroducer {
  HashPragma,
  CPragmaOperator,
  MsPragmaOperator
};

struct ReplayPragmaStart {
  ReplayPragmaIntroducer introducer;
  // Clang reports the '#' or operator token, not the pragma payload.
  ReplayLocations location;
};

// Describes the frontend run, not completeness of dependency discovery.
// Even an error-free run supplies only the callbacks listed below.
enum class ReplayRun { NotRun, EndedWithoutError, EndedWithError };

struct ProfileReplayEvidence {
  // Configured epoch; run separately records whether the frontend ran.
  std::uint64_t sourceDateEpoch = replaySourceDateEpoch;
  ReplayRun run = ReplayRun::NotRun;
  std::vector<ReplayLookup> lookups;
  std::vector<ReplayBuiltinUse<ReplayProbeBuiltin>> probeBuiltins;
  std::vector<ReplayPragmaStart> pragmaStarts;
  std::vector<ReplayBuiltinUse<ReplayTimeBuiltin>> timeBuiltins;
  std::vector<ReplayBuiltinUse<ReplayFileBuiltin>> fileBuiltins;
  ReplaySourceLocationEvidence sourceLocation;
  ReplayEffectiveSettings settings;
};

struct RestrictedIncludeEvidence;
void registerReplayCallbacks(clang::Preprocessor &pp,
                             ProfileReplayEvidence &evidence,
                             RestrictedIncludeEvidence *restricted = nullptr);

// Walk only the retained AST of a successful parse, once and without
// evaluation.
void collectReplaySourceLocationExpressions(
    clang::ASTContext &context, ReplaySourceLocationEvidence &evidence);

} // namespace lcm
#endif
