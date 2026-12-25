#ifndef LCM_FUNCTION_CORRESPONDENCE_PROFILE_EVIDENCE_H
#define LCM_FUNCTION_CORRESPONDENCE_PROFILE_EVIDENCE_H

#include "function_correspondence/correspondence.h"

#include "clang/Basic/SourceLocation.h"
#include "llvm/ADT/ArrayRef.h"
#include "llvm/ADT/STLFunctionalExtras.h"

namespace clang {
class ASTContext;
class FunctionDecl;
} // namespace clang

namespace lcm {

struct OwnedEffectiveDefinition {
  std::optional<BodyBraces> braces;
};

struct ProfileCorrespondence {
  // False means that the file's buffer was not available. An observed, valid
  // TU may instead have zero definitions or zero pairs.
  bool astObserved = false;
  std::vector<OwnedEffectiveDefinition> definitions;
  std::vector<FunctionCorrespondence> pairs;
};

// Records only provenance needed for definition identity. It is not used for
// AST point counting or the published PP event stream.
using DefinitionObserver =
    llvm::function_ref<void(const clang::FunctionDecl &, std::size_t)>;

// Pair the E definitions written in one file with its S index (ADR-016,
// ADR-022, ADR-024). `inclusions` are the file's inclusions in the
// translation unit (the main file: its main FileID); a definition belongs to
// the file when its name is expanded in one of them.
ProfileCorrespondence matchDefinitions(clang::ASTContext &ctx,
                                       const IndexedMain &source,
                                       llvm::ArrayRef<clang::FileID> inclusions,
                                       DefinitionObserver observe = nullptr);

} // namespace lcm

#endif
