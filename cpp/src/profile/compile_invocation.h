#ifndef LCM_PROFILE_COMPILE_INVOCATION_H
#define LCM_PROFILE_COMPILE_INVOCATION_H

#include "llvm/ADT/IntrusiveRefCntPtr.h"

#include <memory>
#include <string>
#include <vector>

namespace clang {
class CompilerInvocation;
}
namespace llvm::vfs {
class FileSystem;
}

namespace lcm {

struct ProfileInput;

// Turn the compile command into a syntax-only frontend invocation with Clang's
// driver. Header search is restricted to ADR-016's list. Returns null and the
// driver/frontend messages when Clang rejects the arguments.
std::shared_ptr<clang::CompilerInvocation>
createCompileInvocation(const ProfileInput &input,
                        llvm::IntrusiveRefCntPtr<llvm::vfs::FileSystem> fs,
                        std::vector<std::string> &rejections);

} // namespace lcm
#endif
