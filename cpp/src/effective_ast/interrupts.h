#ifndef LCM_EFFECTIVE_AST_INTERRUPTS_H
#define LCM_EFFECTIVE_AST_INTERRUPTS_H

#include "llvm/ADT/ArrayRef.h"

#include <string>
#include <vector>

namespace clang {
class FunctionDecl;
class SourceLocation;
class SourceManager;
} // namespace clang

namespace lcm {

// ADR-068: what the expanded AST says about a function definition being an
// interrupt handler in this translation unit.
struct Interrupt {
  // The interrupt handler attributes Clang accepted for the profile's target,
  // each as its name and arguments (`interrupt("IRQ")`, `signal`), sorted and
  // distinct.
  std::vector<std::string> attributes;
  // Clang warned that an attribute written in a declaration of the function is
  // unknown or ignored for the target (-Wunknown-attributes,
  // -Wignored-attributes): whether it is a handler cannot be decided.
  bool ignoredAttribute;
  bool operator==(const Interrupt &other) const {
    return attributes == other.attributes &&
           ignoredAttribute == other.ignoredAttribute;
  }
};

// `attributeWarnings`: where the unit's -Wunknown-attributes and
// -Wignored-attributes diagnostics are.
Interrupt interruptOf(const clang::SourceManager &sm,
                      const clang::FunctionDecl &definition,
                      llvm::ArrayRef<clang::SourceLocation> attributeWarnings);

} // namespace lcm
#endif
