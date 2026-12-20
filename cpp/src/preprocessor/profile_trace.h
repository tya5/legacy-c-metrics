#ifndef LCM_PROFILE_TRACE_H
#define LCM_PROFILE_TRACE_H

#include "build_profile/build_profile.h"

namespace lcm {

class IndexedMain;
struct ProfileCorrespondence;
struct ProfileComplexity;
struct ProfileConditionalEvidence;
struct ProfileReplayEvidence;

// Observe preprocessing and AST evidence from one virtual TU.
llvm::json::Object traceProfile(const BuildProfile &profile);

// Internal evidence channel, not serialized. Observe the same ParseAST
// session; do not run a second frontend or recover data from JSON.
llvm::json::Object traceProfile(const BuildProfile &profile,
                                const IndexedMain &source,
                                ProfileCorrespondence &correspondence);

// Internal aggregation from the same observation; the JSON return is unchanged.
llvm::json::Object traceProfile(const BuildProfile &profile,
                                const IndexedMain &source,
                                ProfileComplexity &complexity);

// Observe conditional callbacks in that same normal frontend, in a separate
// typed output. No epoch override or change to the JSON.
llvm::json::Object traceProfile(const BuildProfile &profile,
                                const IndexedMain &source,
                                ProfileComplexity &complexity,
                                ProfileConditionalEvidence &conditional);

// Opt-in: fix the PP epoch and record limited callback evidence. Neither the
// returned JSON nor these observations are a replay eligibility decision.
llvm::json::Object traceProfile(const BuildProfile &profile,
                                ProfileReplayEvidence &replay);

// Combine the internal channels in one fixed-epoch frontend session. Neither
// output is an eligibility decision, and both remain outside the wire result.
llvm::json::Object traceProfile(const BuildProfile &profile,
                                const IndexedMain &source,
                                ProfileComplexity &complexity,
                                ProfileReplayEvidence &replay);

} // namespace lcm
#endif
