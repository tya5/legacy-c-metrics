#include "function_correspondence/correspondence.h"

#include <cstdlib>
#include <iostream>
#include <limits>

namespace {

using namespace lcm;
using Macro = HeaderMacroEvidence;

void require(bool condition, const char *message) {
  if (!condition) {
    std::cerr << message << '\n';
    std::exit(1);
  }
}

// All E candidates are synthetic inputs to the matcher: no AST, PP, or
// locations copied from SourceFunction. The expected locations come from
// distinct substrings of the test's physical main buffer.
DefinitionAnchors at(llvm::StringRef bytes, llvm::StringRef definition,
                     llvm::StringRef name) {
  const auto begin = bytes.find(definition);
  const auto nameAt = definition.find(name);
  const auto bodyOpen = definition.find('{');
  const auto bodyClose = definition.rfind('}');
  require(begin != llvm::StringRef::npos && nameAt != llvm::StringRef::npos &&
              bodyOpen != llvm::StringRef::npos && bodyClose > bodyOpen &&
              bodyClose < definition.size(),
          "test needs a literal written definition");
  return {begin, begin + nameAt, begin + bodyOpen, begin + bodyClose};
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
      {"f", at(source.bytes(), "int f(void){return 1;}", "f"),
       Macro::NoExpansion},
      0);
  one(source,
      {"f", at(source.bytes(), "int f(void){return 0;}", "f"),
       Macro::NoExpansion},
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
      "f", at(source.bytes(), definition, "f"), Macro::NoExpansion};
  // The selected body arm (including its possible macro expansions) does
  // not alter any effective definition anchor or the header-only evidence.
  one(source, definitionInEitherProfile, 0);

  constexpr llvm::StringLiteral unknown("int f(int x) { T y = x; return y; }");
  const IndexedMain unproven(std::string("typedef int T;\n") + unknown.str());
  require(unproven.index().functions.size() == 1 &&
              !unproven.index().functions[0].complexity.value &&
              unproven.index().functions[0].complexity.failure,
          "fixture must prove the boundary but not the branch complexity");
  one(unproven, {"f", at(unproven.bytes(), unknown, "f"), Macro::NoExpansion},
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
  const auto f = at(source.bytes(), "int f(void){return 1;}", "f");
  const auto g = at(source.bytes(), "int g(void){return 2;}", "g");
  // Deliberately reverse E order; pair indices must still refer to the inputs.
  const EffectiveDefinitionCandidate reversed[] = {
      {"g", g, Macro::NoExpansion}, {"f", f, Macro::NoExpansion}};
  const auto pairs = matchFunctions(source, {source.bytes(), reversed});
  require(pairs.size() == 2 && pairs[0].sourceIndex == 0 &&
              pairs[0].effectiveIndex == 1 && pairs[1].sourceIndex == 1 &&
              pairs[1].effectiveIndex == 0,
          "same-line definitions must be distinguished by physical tokens");

  const DefinitionAnchors inherited{0, 4, f.bodyOpen, f.bodyClose};
  require(matchFunctions(
              source, {source.bytes(), {{"f", inherited, Macro::NoExpansion}}})
              .empty(),
          "an inherited or canonical-declaration start is not a match");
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
  one(source,
      {"name", at(source.bytes(), definition, "na"), Macro::NoExpansion}, 0);
}

void closingAnchorIsATokenStart() {
  const IndexedMain source("int f(void) <% return 0; %>");
  require(source.index().functions.size() == 1 &&
              source.index().functions[0].range.end == Position{1, 27},
          "existing range includes both bytes of the closing brace digraph");
  one(source, {"f", DefinitionAnchors{0, 4, 12, 25}, Macro::NoExpansion}, 0);
}

void evidenceFailures() {
  constexpr llvm::StringLiteral definition("int f(T x) { return x; }");
  const IndexedMain source(
      std::string("#if MACRO\n#define T int\n#else\ntypedef int T;\n#endif\n") +
      definition.str());
  require(source.index().functions.size() == 1, "raw definition is available");
  const auto anchors = at(source.bytes(), definition, "f");
  const EffectiveDefinitionCandidate direct{"f", anchors, Macro::NoExpansion};
  // The typedef arm has no header expansion; the macro arm does. Synthetic
  // producer observations differ only in actual header evidence.
  one(source, direct, 0);
  const EffectiveDefinitionCandidate rejected[] = {
      {"f", anchors, Macro::Expansion},
      {"f", anchors, Macro::Unproven},
      {"f", std::nullopt, Macro::NoExpansion},
      {"wrong", anchors, Macro::NoExpansion},
      {"f",
       DefinitionAnchors{anchors.declaration + 1, anchors.name,
                         anchors.bodyOpen, anchors.bodyClose},
       Macro::NoExpansion},
      {"f",
       DefinitionAnchors{anchors.declaration, anchors.name + 1,
                         anchors.bodyOpen, anchors.bodyClose},
       Macro::NoExpansion},
      {"f",
       DefinitionAnchors{anchors.declaration, anchors.name,
                         anchors.bodyOpen + 1, anchors.bodyClose},
       Macro::NoExpansion},
      {"f",
       DefinitionAnchors{anchors.declaration, anchors.name, anchors.bodyOpen,
                         anchors.bodyClose - 1},
       Macro::NoExpansion},
      {"f",
       DefinitionAnchors{anchors.declaration, anchors.name, anchors.bodyOpen,
                         std::numeric_limits<std::size_t>::max()},
       Macro::NoExpansion},
  };
  for (const auto &candidate : rejected)
    require(matchFunctions(source, {source.bytes(), {candidate}}).empty(),
            "absent, mismatched or unproved evidence must not produce a pair");

  const EffectiveDefinitionCandidate duplicate[] = {direct, direct};
  const EffectiveDefinitionCandidate competing[] = {direct, rejected[1]};
  const EffectiveDefinitionCandidate wrongName[] = {rejected[3], direct};
  for (llvm::ArrayRef<EffectiveDefinitionCandidate> candidates :
       {llvm::ArrayRef<EffectiveDefinitionCandidate>(duplicate),
        llvm::ArrayRef<EffectiveDefinitionCandidate>(competing),
        llvm::ArrayRef<EffectiveDefinitionCandidate>(wrongName)})
    require(
        matchFunctions(source, {source.bytes(), candidates}).empty(),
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
  const IndexedMain generated("#define DEF(n) int n(void){return 0;}\nDEF(f)\n"
                              "#define NAME g\nint NAME(void) {}\n");
  const EffectiveDefinitionCandidate macroDefined[] = {
      {"f", std::nullopt, Macro::Unproven},
      {"g", std::nullopt, Macro::Expansion},
  };
  require(matchFunctions(generated, {generated.bytes(), macroDefined}).empty(),
          "generated names or definitions without direct anchors cannot match");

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
      {"split",
       at(unresolved.bytes(), "int split(void) {\n#if A\n  return 0; }",
          "split"),
       Macro::NoExpansion},
      {"attr", at(unresolved.bytes(), decorated, "attr(void)"),
       Macro::NoExpansion},
      {"kept", at(unresolved.bytes(), "int kept(void) {}", "kept"),
       Macro::NoExpansion},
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
