#ifndef LCM_PROFILE_REPLAY_WIRE_H
#define LCM_PROFILE_REPLAY_WIRE_H

#include "build_profile/build_profile.h"
#include "function_correspondence/correspondence.h"

namespace lcm {

// #43: private transfer only, distinct from the restricted runner and from
// the legacy path/profile_trace and source_snapshot contracts.
std::optional<BuildProfile>
parseProfileReplay(llvm::StringRef raw, const llvm::json::Object &request);
llvm::json::Object profileReplayRecord(const BuildProfile &profile,
                                       const IndexedMain &main);

} // namespace lcm
#endif
