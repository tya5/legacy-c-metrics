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

// All E candidates are synthetic inputs to the matcher: no AST, PP, or
// locations copied from SourceFunction. The expected locations come from
// distinct substrings of the test's physical main buffer.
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

void exclusiveArms() {
  const IndexedMain source("#if A\nint f(void){return 1;}\n"
                           "#else\nint f(void){return 0;}\n#endif\n");
  const auto &functions = source.index().functions;
  require(functions.size() == 2 && functions[0].name == functions[1].name,
          "#12 must retain both physical definitions of f");
  require(functions[0].conditionPath == std::vector<Position>{{1, 1}} &&
              functions[1].conditionPath == std::vector<Position>{{3, 1}},
          "pairs must retain the existing source conditional identity");
  one(source,
      {at(source.bytes(), "int f(void){return 1;}")},
      0);
  one(source,
      {at(source.bytes(), "int f(void){return 0;}")},
      1);
  require(matchFunctions(source, {source.bytes(), {}}).empty(),
          "an absent E definition creates no value or pair");
}

void commonDefinition() {
  constexpr llvm::StringLiteral definition(
      "void f(int x) {\n#if A\n  if (x) {}\n#else\n  LOOP(x);\n#endif\n}");
  const IndexedMain source(
      llvm::StringRef("#define LOOP(x) while (x) {}\n").str() +
      definition.str());
  const auto &functions = source.index().functions;
  require(functions.size() == 1 && functions[0].conditionPath.empty(),
          "body-only choice cannot become part of the definition identity");
  const EffectiveDefinitionCandidate definitionInEitherProfile{
      at(source.bytes(), definition)};
  // The selected body arm (including its possible macro expansions) does
  // not alter any effective definition anchor.
  one(source, definitionInEitherProfile, 0);

  constexpr llvm::StringLiteral unknown("int f(int x) { T y = x; return y; }");
  const IndexedMain unproven(std::string("typedef int T;\n") + unknown.str());
  require(unproven.index().functions.size() == 1 &&
              !unproven.index().functions[0].complexity.value &&
              unproven.index().functions[0].complexity.failure,
          "fixture must prove the boundary but not the branch complexity");
  one(unproven, {at(unproven.bytes(), unknown)},
      0);
}

void definitionNotDeclaration() {
  const IndexedMain source(
      "int f(void) asm(\"alias\");\n#line 900 \"elsewhere.c\"\n"
      "int f(void){return 1;} int g(void){return 2;}\n");
  const auto &functions = source.index().functions;
  require(functions.size() == 2 && functions[0].range.start == Position{3, 1} &&
              functions[1].range.start[0] == 3,
          "#line and an asm-labelled prototype do not move the definition");
  const auto f = at(source.bytes(), "int f(void){return 1;}");
  const auto g = at(source.bytes(), "int g(void){return 2;}");
  // Deliberately reverse E order; pair indices must still refer to the inputs.
  const EffectiveDefinitionCandidate reversed[] = {{g}, {f}};
  const auto pairs = matchFunctions(source, {source.bytes(), reversed});
  require(pairs.size() == 2 && pairs[0].sourceIndex == 0 &&
              pairs[0].effectiveIndex == 1 && pairs[1].sourceIndex == 1 &&
              pairs[1].effectiveIndex == 0,
          "same-line definitions must be distinguished by physical tokens");
}

void physicalOffsetsSurviveSplices() {
  constexpr llvm::StringLiteral definition(
      "int na\\\r\nme(void) { return 0; }");
  const IndexedMain source(std::string("/* comment */\\\r\n") +
                           definition.str());
  require(
      source.index().functions.size() == 1 &&
          source.index().functions[0].range.start == Position{2, 1} &&
          source.index().functions[0].name == "name",
      "existing physical declaration range and cleaned name survive splices");
  one(source, {at(source.bytes(), definition)}, 0);
}

void closingAnchorIsATokenStart() {
  const IndexedMain source("int f(void) <% return 0; %>");
  require(source.index().functions.size() == 1 &&
              source.index().functions[0].range.end == Position{1, 27},
          "existing range includes both bytes of the closing brace digraph");
  one(source, {BodyBraces{12, 25}}, 0);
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

  const EffectiveDefinitionCandidate duplicate[] = {direct, direct};
  require(
      matchFunctions(source, {source.bytes(), duplicate}).empty(),
      "a competing observation must not be filtered away to force a match");

  auto otherBytes = source.bytes().str();
  require(matchFunctions(source, {otherBytes, {direct}}).size() == 1,
          "equivalent bytes need not share an allocation");
  otherBytes[0] = ' ';
  require(
      matchFunctions(source, {otherBytes, {direct}}).empty(),
      "equal offsets and size in a different main byte snapshot cannot match");
}

void generatedAndUnresolvedDefinitions() {
  constexpr llvm::StringLiteral renamed("int NAME(void) {}");
  const IndexedMain generated("#define DEF(n) int n(void){return 0;}\nDEF(f);\n"
                              "#define NAME g\n" +
                              renamed.str() + "\n");
  require(generated.index().functions.size() == 1 &&
              generated.index().functions[0].name == "NAME",
          "the source index sees the written NAME definition only");
  // ADR-022: the generated definition has no written braces; the one whose
  // name comes from a macro has, and corresponds by them alone.
  const EffectiveDefinitionCandidate observed[] = {
      {std::nullopt},
      {at(generated.bytes(), renamed)},
  };
  const auto renamedPairs =
      matchFunctions(generated, {generated.bytes(), observed});
  require(renamedPairs.size() == 1 && renamedPairs[0].sourceIndex == 0 &&
              renamedPairs[0].effectiveIndex == 1,
          "a definition without written braces cannot match; written braces "
          "match whatever the name");

  constexpr llvm::StringLiteral decorated(
      "__attribute__((unused)) int attr(void) { return 0; }");
  const IndexedMain unresolved("int split(void) {\n#if A\n  return 0; "
                               "}\n#else\n  return 1; }\n#endif\n" +
                               decorated.str() + "\nint kept(void) {}\n");
  require(unresolved.index().functions.size() == 1 &&
              unresolved.index().functions[0].name == "kept" &&
              unresolved.index().diagnostics.size() == 2,
          "#12 must not create a source definition for ambiguous/unsupported "
          "syntax");
  const EffectiveDefinitionCandidate candidates[] = {
      {at(unresolved.bytes(), "int split(void) {\n#if A\n  return 0; }")},
      {at(unresolved.bytes(), decorated)},
      {at(unresolved.bytes(), "int kept(void) {}")},
  };
  const auto pairs =
      matchFunctions(unresolved, {unresolved.bytes(), candidates});
  require(pairs.size() == 1 && pairs[0].sourceIndex == 0 &&
              pairs[0].effectiveIndex == 2,
          "only the independently proved later definition can correspond");
}

} // namespace

int main() {
  exclusiveArms();
  commonDefinition();
  definitionNotDeclaration();
  physicalOffsetsSurviveSplices();
  closingAnchorIsATokenStart();
  evidenceFailures();
  generatedAndUnresolvedDefinitions();
}
