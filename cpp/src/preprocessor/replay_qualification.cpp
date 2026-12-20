#include "preprocessor/replay_qualification.h"

namespace lcm {
namespace {

bool nonportable(const ReplayLookupPath &path) {
  return path.rooted || path.drivePrefixed || path.uncLike || path.backslash ||
         path.parentComponent;
}

} // namespace

ReplayQualification assessClosedReplay(const ProfileReplayEvidence &evidence) {
  using Exclusion = ReplayExclusion;
  using Gap = ReplayProofGap;
  ReplayQualification result;
  // This consumer has no completeness proof for the frontend's capabilities,
  // even on a clean, closed run. Keep this gap alongside any exclusions.
  result.proofGaps.push_back({Gap::CapabilityAuditMissing, {}, {}});
  switch (evidence.run) {
  case ReplayRun::NotRun:
    result.proofGaps.push_back({Gap::FrontendNotRun, {}, {}});
    break;
  case ReplayRun::EndedWithError:
    result.exclusions.push_back({Exclusion::FrontendError, {}, {}});
    break;
  case ReplayRun::EndedWithoutError:
    break;
  }
  for (const auto &lookup : evidence.lookups) {
    if (nonportable(lookup.path))
      result.exclusions.push_back(
          {Exclusion::NonportableLookup, lookup.operand, lookup.directive});
    if (lookup.kind == ReplayLookupKind::Include &&
        lookup.form == ReplayLookupForm::IncludeNext)
      result.exclusions.push_back(
          {Exclusion::IncludeNextDirective, lookup.operand, lookup.directive});
  }
  for (const auto &probe : evidence.probeBuiltins)
    if (probe.kind == ReplayProbeBuiltin::HasIncludeNext)
      result.exclusions.push_back(
          {Exclusion::HasIncludeNextExpansion, probe.invocation, {}});
  for (const auto &macro : evidence.fileBuiltins)
    result.exclusions.push_back(
        {Exclusion::FileMacroExpansion, macro.invocation, {}});
  for (const auto &pragma : evidence.pragmaStarts)
    result.proofGaps.push_back(
        {Gap::PragmaHandlerUnproven, pragma.location, {}});

  const auto &source = evidence.sourceLocation;
  if (!source.tokenWatcherInstalled)
    result.proofGaps.push_back(
        {Gap::SourceLocationWatcherNotInstalled, {}, {}});
  switch (source.astWalk) {
  case ReplaySourceLocationWalk::NotRun:
    result.proofGaps.push_back({Gap::RetainedAstWalkNotRun, {}, {}});
    break;
  case ReplaySourceLocationWalk::Interrupted:
    result.proofGaps.push_back({Gap::RetainedAstWalkInterrupted, {}, {}});
    break;
  case ReplaySourceLocationWalk::VisitedRetainedAst:
    break;
  }
  for (const auto &expr : source.astExpressions)
    result.exclusions.push_back(
        {Exclusion::SourceLocationExpression, expr.invocation, {}});
  // Do not match a token to a confirmed expression, even when the location
  // and kind agree. These are independently limited observation channels.
  for (const auto &token : source.tokenCandidates)
    result.proofGaps.push_back(
        {Gap::SourceLocationTokenCandidate, token.invocation, {}});
  return result;
}

} // namespace lcm
