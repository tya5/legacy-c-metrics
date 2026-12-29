#include "function_correspondence/correspondence.h"

#include <cstdlib>
#include <iostream>
#include <limits>

namespace {

using namespace lcm;

void require(bool condition, const char *message) {
  if (!condition) {
    std::cerr << message << '\n';
    std::exit(1);
  }
}

// ADR-016/022: the matcher pairs a source definition only on exact, unique
// evidence from the same main bytes. These inputs cannot come from a real
// frontend (a competing candidate, wrong offsets, other bytes), so only
// synthetic E candidates reach them. Real-frontend correspondence is proved in
// ast_function_correspondence_test.cpp and crates/lcm-cpp-bridge/tests/
// profile_analysis.rs. The expected locations come from distinct substrings
// of the test's physical main buffer.
BodyBraces at(llvm::StringRef bytes, llvm::StringRef definition) {
  const auto begin = bytes.find(definition);
  const auto bodyOpen = definition.find('{');
  const auto bodyClose = definition.rfind('}');
  require(begin != llvm::StringRef::npos &&
              bodyOpen != llvm::StringRef::npos && bodyClose > bodyOpen &&
              bodyClose < definition.size(),
          "test needs a literal written definition");
  return {begin + bodyOpen, begin + bodyClose};
}

void one(const IndexedMain &source, EffectiveDefinitionCandidate effective,
         std::size_t expected) {
  const auto pairs = matchFunctions(source, {source.bytes(), {effective}});
  require(pairs.size() == 1 && pairs[0].sourceIndex == expected &&
              pairs[0].effectiveIndex == 0,
          "expected exactly the physical source definition for synthetic E");
}

void evidenceFailures() {
  constexpr llvm::StringLiteral definition("int f(T x) { return x; }");
  const IndexedMain source(
      std::string("#if MACRO\n#define T int\n#else\ntypedef int T;\n#endif\n") +
      definition.str());
  require(source.index().functions.size() == 1, "raw definition is available");
  const auto braces = at(source.bytes(), definition);
  const EffectiveDefinitionCandidate direct{braces};
  // ADR-019: whether T is a macro or a typedef in a profile does not affect
  // the identity of the written definition.
  one(source, direct, 0);
  const EffectiveDefinitionCandidate rejected[] = {
      {std::nullopt},
      {BodyBraces{braces.open + 1, braces.close}},
      {BodyBraces{braces.open, braces.close - 1}},
      {BodyBraces{braces.open, std::numeric_limits<std::size_t>::max()}},
  };
  for (const auto &candidate : rejected)
    require(matchFunctions(source, {source.bytes(), {candidate}}).empty(),
            "absent, mismatched or unproved evidence must not produce a pair");

  // ADR-083: a unit that reads the file twice has two E definitions of the one
  // that is written; both are its, and neither is filtered away.
  const EffectiveDefinitionCandidate repeated[] = {direct, direct};
  const auto pairs = matchFunctions(source, {source.bytes(), repeated});
  require(pairs.size() == 2 && pairs[0].sourceIndex == 0 &&
              pairs[0].effectiveIndex == 0 && pairs[1].sourceIndex == 0 &&
              pairs[1].effectiveIndex == 1,
          "every E definition of one written body pairs with it");

  auto otherBytes = source.bytes().str();
  require(matchFunctions(source, {otherBytes, {direct}}).size() == 1,
          "equivalent bytes need not share an allocation");
  otherBytes[0] = ' ';
  require(
      matchFunctions(source, {otherBytes, {direct}}).empty(),
      "equal offsets and size in a different main byte snapshot cannot match");
}

} // namespace

int main() { evidenceFailures(); }
