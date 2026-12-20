#ifndef LCM_FUNCTION_CORRESPONDENCE_PROFILE_EVIDENCE_H
#define LCM_FUNCTION_CORRESPONDENCE_PROFILE_EVIDENCE_H

#include "function_correspondence/correspondence.h"

#include "clang/Basic/SourceLocation.h"
#include "llvm/ADT/STLFunctionalExtras.h"

#include <utility>

namespace clang {
class ASTContext;
class FunctionDecl;
class Preprocessor;
class SourceManager;
} // namespace clang

namespace lcm {

struct OwnedEffectiveDefinition {
  std::string name;
  std::optional<DefinitionAnchors> directAnchors;
  HeaderMacroEvidence headerMacros = HeaderMacroEvidence::Unproven;
};

struct ProfileCorrespondence {
  // False means that no successful AST/buffer evidence was supplied. An
  // observed, valid TU may instead have zero definitions or zero pairs.
  bool astObserved = false;
  std::vector<OwnedEffectiveDefinition> definitions;
  std::vector<FunctionCorrespondence> pairs;
};

// Records only provenance needed for definition identity. It is not used for
// AST point counting or the published PP event stream.
using DefinitionObserver =
    llvm::function_ref<void(const clang::FunctionDecl &, std::size_t)>;

class DefinitionMacroEvidence {
public:
  void registerWith(clang::Preprocessor &pp);
  ProfileCorrespondence match(clang::ASTContext &ctx, const IndexedMain &source,
                              DefinitionObserver observe = nullptr);

private:
  friend class DefinitionCallbacks;
  void observe(const clang::Preprocessor &pp, clang::SourceLocation name,
               clang::SourceRange invocation);
  const clang::SourceManager *manager = nullptr;
  bool complete = false;
  using Interval = std::pair<std::size_t, std::size_t>; // [begin, end)
  std::vector<Interval> exact;
  std::vector<Interval> uncertain;
};

} // namespace lcm

#endif
