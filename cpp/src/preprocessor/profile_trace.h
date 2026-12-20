#ifndef LCM_PROFILE_TRACE_H
#define LCM_PROFILE_TRACE_H

#include "build_profile/build_profile.h"

namespace lcm {

// Observe preprocessing and AST evidence from one virtual TU.
llvm::json::Object traceProfile(const BuildProfile &profile);

} // namespace lcm
#endif
