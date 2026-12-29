#ifndef LCM_EFFECTIVE_AST_INTERRUPTS_H
#define LCM_EFFECTIVE_AST_INTERRUPTS_H

#include "clang/Basic/SourceLocation.h"
#include "llvm/ADT/ArrayRef.h"

#include <optional>
#include <set>
#include <string>
#include <utility>
#include <vector>

namespace clang {
class Diagnostic;
class FunctionDecl;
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
  // -Wignored-attributes) and it is not one that has nothing to do with
  // interrupts (ADR-092): whether it is a handler cannot be decided.
  bool ignoredAttribute;
  bool operator==(const Interrupt &other) const {
    return attributes == other.attributes &&
           ignoredAttribute == other.ignoredAttribute;
  }
};

// Such a warning: where it is and the attribute's name, without the `__` around
// it (empty when Clang's diagnostic names none).
struct AttributeWarning {
  clang::SourceLocation at;
  std::string attribute;
};

// The warning of a -Wunknown-attributes or -Wignored-attributes diagnostic;
// none when its attribute is one of GCC's common function attributes (ADR-092).
std::optional<AttributeWarning>
attributeWarningOf(const clang::Diagnostic &diagnostic);

// The warnings that made a judgement unknown, each attribute once: the raw
// encoding of its location and its name.
using DecidingAttributes =
    std::set<std::pair<clang::SourceLocation::UIntTy, std::string>>;

// `warnings`: the unit's attribute warnings; those that are about `definition`
// are added to `deciding`.
Interrupt interruptOf(const clang::SourceManager &sm,
                      const clang::FunctionDecl &definition,
                      llvm::ArrayRef<AttributeWarning> warnings,
                      DecidingAttributes &deciding);

} // namespace lcm
#endif
