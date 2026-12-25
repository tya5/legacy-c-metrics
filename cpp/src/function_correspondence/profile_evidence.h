#ifndef LCM_FUNCTION_CORRESPONDENCE_PROFILE_EVIDENCE_H
#define LCM_FUNCTION_CORRESPONDENCE_PROFILE_EVIDENCE_H

#include "function_correspondence/correspondence.h"

#include "llvm/ADT/STLFunctionalExtras.h"

namespace clang {
class ASTContext;
class FunctionDecl;
} // namespace clang

namespace lcm {

struct OwnedEffectiveDefinition {
  std::string name;
  std::optional<WrittenAnchors> directAnchors;
};

struct ProfileCorrespondence {
  // False means that the main buffer was not available. An observed, valid
  // TU may instead have zero definitions or zero pairs.
  bool astObserved = false;
  std::vector<OwnedEffectiveDefinition> definitions;
  std::vector<FunctionCorrespondence> pairs;
};

// Records only provenance needed for definition identity. It is not used for
// AST point counting or the published PP event stream.
using DefinitionObserver =
    llvm::function_ref<void(const clang::FunctionDecl &, std::size_t)>;

// Pair the main file's E definitions with the S index (ADR-016, ADR-019).
ProfileCorrespondence matchDefinitions(clang::ASTContext &ctx,
                                       const IndexedMain &source,
                                       DefinitionObserver observe = nullptr);

} // namespace lcm

#endif
