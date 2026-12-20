#ifndef LCM_RESTRICTED_PROFILE_H
#define LCM_RESTRICTED_PROFILE_H

#include "function_correspondence/complexity.h"
#include "preprocessor/replay_evidence.h"

#include <cstddef>

namespace lcm {

class IndexedMain;
struct BuildProfile;

// A stage/result of the internal trial, not a qualification decision.
enum class RestrictedProfileState {
  InvalidTargetInput,
  InvalidSnapshot,
  MainBytesMismatch,
  InvalidRootPath,
  DuplicateRoot,
  MissingRoot,
  NonDirectoryRoot,
  TargetInitializationFailed,
  EffectiveSettingsMismatch,
  PragmaStarted,
  FrontendError,
  CompletedForEvidence
};

// Reached callbacks only. In particular, a malformed directive can return
// before InclusionDirective. Neither zero counts nor an error-free frontend
// are a capability/qualification verdict. These channels are not joined.
struct RestrictedIncludeEvidence {
  std::size_t includeNextNotifications = 0;
  std::size_t importNotifications = 0;
  std::size_t hasIncludeNextExpansions = 0;
};

struct RestrictedProfileResult {
  RestrictedProfileState state = RestrictedProfileState::InvalidSnapshot;
  ProfileReplayEvidence replay;
  RestrictedIncludeEvidence includeEvidence;
  // The caller still owns the unchanged S/P index. Computed E/D and AST
  // evidence are withheld if an active pragma makes this trial non-equivalent.
  ProfileComplexity complexity;
  // Clang IDs for internal trial checks only; not ordinary diagnostics and
  // not suitable for projection into a product result.
  std::vector<unsigned> trialErrorIds;
};

// Internal test-only runner. Not an allowlist, eligibility decision, or
// assurance about time APIs or all source-driven frontend paths. Never returns
// ordinary trace JSON or diagnostics from a potentially modified frontend.
RestrictedProfileResult runRestrictedProfile(const BuildProfile &profile,
                                             const IndexedMain &main);

} // namespace lcm
#endif
