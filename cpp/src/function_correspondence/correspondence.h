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

// ADR-019: a definition is identified by its name token and body braces as
// written in the main file. Macro expansions elsewhere in the header (the
// return type, the parameter list) do not affect the identity.
struct WrittenAnchors {
  std::size_t name;
  std::size_t bodyOpen;
  std::size_t bodyClose;
};

struct EffectiveDefinitionCandidate {
  llvm::StringRef name;
  // Present only if the producer proved all three locations are direct,
  // non-macro token starts from the same physical main as EffectiveMain.
  // Expansion and spelling fallbacks do not meet this contract.
  std::optional<WrittenAnchors> directAnchors;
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
