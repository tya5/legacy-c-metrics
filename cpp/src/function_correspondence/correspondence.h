#ifndef LCM_FUNCTION_CORRESPONDENCE_CORRESPONDENCE_H
#define LCM_FUNCTION_CORRESPONDENCE_CORRESPONDENCE_H

#include "source_index/source_index.h"

#include "llvm/ADT/ArrayRef.h"

namespace lcm {

// Bind the index to the bytes that actually produced it. This adapter owns
// the immutable snapshot instead of accepting an independently built index
// and trusting the caller to attach the right bytes to it. Source-only
// clients that do not need correspondence can continue to call indexSource.
class IndexedMain {
public:
  explicit IndexedMain(std::string bytes);
  llvm::StringRef bytes() const { return main; }
  const SourceIndex &index() const { return source; }

private:
  std::string main;
  SourceIndex source;
};

// ADR-022: a definition is identified by its body braces as written in the
// main file; only one definition has a body at those positions. The header
// (the name included) may come from macro expansions.
struct BodyBraces {
  std::size_t open;
  std::size_t close;
};

struct EffectiveDefinitionCandidate {
  // Present only if the producer proved both braces are direct, non-macro
  // token starts from the same physical main as EffectiveMain. Expansion and
  // spelling fallbacks do not meet this contract.
  std::optional<BodyBraces> braces;
};

// Borrowed observation: both fields come from one effective main snapshot.
// References must remain valid for the duration of the synchronous match.
struct EffectiveMain {
  llvm::StringRef bytes;
  llvm::ArrayRef<EffectiveDefinitionCandidate> definitions;
};

struct FunctionCorrespondence {
  std::size_t sourceIndex;    // IndexedMain::index().functions
  std::size_t effectiveIndex; // EffectiveMain::definitions
};

// Return only proved one-to-one pairs, in source-index order. Callers use
// the matched SourceFunction's conditionPath and independent measurements.
// No pair is a lack of correspondence evidence, not proof of inactivity.
std::vector<FunctionCorrespondence> matchFunctions(const IndexedMain &source,
                                                   EffectiveMain effective);

} // namespace lcm

#endif
