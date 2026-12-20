#ifndef LCM_REPLAY_QUALIFICATION_H
#define LCM_REPLAY_QUALIFICATION_H

#include "preprocessor/replay_evidence.h"

namespace lcm {

enum class ReplayQualificationState { Excluded, Unproven };

enum class ReplayExclusion {
  FrontendError,
  NonportableLookup,
  FileMacroExpansion,
  SourceLocationExpression,
  IncludeNextDirective,
  HasIncludeNextExpansion
};

enum class ReplayProofGap {
  CapabilityAuditMissing,
  FrontendNotRun,
  SourceLocationWatcherNotInstalled,
  RetainedAstWalkNotRun,
  RetainedAstWalkInterrupted,
  PragmaHandlerUnproven,
  SourceLocationTokenCandidate
};

template <typename Reason> struct ReplayFinding {
  Reason reason;
  // Only file-backed coordinates from the original observation. A finding can
  // be proved even if all of its coordinates are unavailable.
  ReplayLocations location;
  std::optional<ReplayPhysicalPoint> directive;
};

struct ReplayQualification {
  std::vector<ReplayFinding<ReplayExclusion>> exclusions;
  std::vector<ReplayFinding<ReplayProofGap>> proofGaps;

  ReplayQualificationState state() const {
    return exclusions.empty() ? ReplayQualificationState::Unproven
                              : ReplayQualificationState::Excluded;
  }
};

// Negative-only internal consumer of one frontend session's typed evidence.
// Does not read JSON, infer target support, or change any metric or diagnostic.
ReplayQualification assessClosedReplay(const ProfileReplayEvidence &evidence);

} // namespace lcm
#endif
