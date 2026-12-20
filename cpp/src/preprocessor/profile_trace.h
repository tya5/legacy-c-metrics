#ifndef LCM_PROFILE_TRACE_H
#define LCM_PROFILE_TRACE_H

#include "build_profile/build_profile.h"

namespace lcm {

// Lex one TU using only its explicit virtual files and Clang's preprocessor.
llvm::json::Object traceProfile(const BuildProfile &profile);

} // namespace lcm
#endif
