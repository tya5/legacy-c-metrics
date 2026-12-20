#include "function_correspondence/profile_evidence.h"
#include "preprocessor/profile_trace.h"

#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>

namespace {

using namespace lcm;
using Macro = HeaderMacroEvidence;

void require(bool ok, const char *message) {
  if (!ok) {
    std::cerr << message << '\n';
    std::exit(1);
  }
}

std::string read(const std::filesystem::path &path) {
  std::ifstream file(path, std::ios::binary);
  require(file.is_open(), "cannot read AST correspondence fixture");
  return {std::istreambuf_iterator<char>(file), {}};
}

void run(llvm::StringRef bytes, const IndexedMain &source, bool enabled,
         ProfileCorrespondence &result) {
  BuildProfile profile;
  profile.target = "x86_64-unknown-linux-gnu";
  profile.directory = "/project";
  profile.mainPath = "main.c";
  profile.mainContent = bytes;
  profile.files = {{profile.mainPath, bytes}};
  profile.macros = {{"ENABLE", enabled ? "1" : "0"}};
  traceProfile(profile, source, result); // Deliberately do not read the JSON.
}

std::size_t effective(const ProfileCorrespondence &result,
                      llvm::StringRef name) {
  for (std::size_t i = 0; i < result.definitions.size(); ++i)
    if (result.definitions[i].name == name)
      return i;
  std::cerr << "missing AST definition evidence: " << name.str() << '\n';
  std::exit(1);
}

bool paired(const ProfileCorrespondence &result, std::size_t s, std::size_t e) {
  for (const auto &pair : result.pairs)
    if (pair.sourceIndex == s && pair.effectiveIndex == e)
      return true;
  return false;
}

void selectedDefinitions(const std::filesystem::path &root) {
  const IndexedMain source(read(root / "arms.c"));
  require(source.index().functions.size() == 4,
          "expected both physical arms and shared definitions");
  require(source.index().functions[0].conditionPath ==
                  std::vector<Position>{{3, 1}} &&
              source.index().functions[1].conditionPath ==
                  std::vector<Position>{{5, 1}} &&
              source.index().functions[2].conditionPath.empty(),
          "use the original #12 condition paths");
  require(!source.index().functions[3].complexity.value,
          "identity can be proved independently of an S measurement");
  for (const bool enabled : {true, false}) {
    ProfileCorrespondence result;
    run(source.bytes(), source, enabled, result);
    require(result.astObserved && result.definitions.size() == 3 &&
                result.pairs.size() == 3,
            "one active definition per name, no prototype candidate");
    require(
        paired(result, enabled ? 0 : 1, effective(result, "alternative")),
        "match only the selected physical arm, without using names as a key");
    const auto shared = effective(result, "shared");
    require(paired(result, 2, shared) &&
                result.definitions[shared].headerMacros == Macro::NoExpansion,
            "selecting a body macro or another arm does not affect the "
            "definition identity");
    require(paired(result, 3, effective(result, "undecided_s")),
            "a failed S measurement is not a failed definition match");
  }
}

void physicalLocations(const std::filesystem::path &root) {
  const IndexedMain source(read(root / "physical.c"));
  ProfileCorrespondence result;
  run(source.bytes(), source, true, result);
  require(result.astObserved && result.pairs.size() == 2,
          "CRLF, phase-2 splices, #line and brace digraphs must match");
  const auto &spliced = result.definitions[effective(result, "spliced")];
  require(spliced.directAnchors.has_value(),
          "spliced name still has physical anchors");
  const auto &a = *spliced.directAnchors;
  require(a.declaration == source.bytes().find("int ") &&
              a.name == source.bytes().find("sp\\\r\nliced") &&
              a.bodyOpen == source.bytes().find("<%") &&
              a.bodyClose == source.bytes().find("%>"),
          "anchor tokens start after leading splices and before a digraph's "
          "trailing byte");
  require(source.index().functions[0].range.start == Position{3, 1} &&
              source.index().functions[0].range.end == Position{7, 2},
          "source physical range is not the #line file or the presumed line "
          "number");

  auto differentBytes = source.bytes().str();
  differentBytes[differentBytes.find("900")] = '8';
  run(differentBytes, source, true, result);
  require(
      result.astObserved && result.definitions.size() == 2 &&
          result.pairs.empty(),
      "the exact same main bytes, not equal offsets, are required for a match");
}

void rejectedMacroEvidence(const std::filesystem::path &root) {
  const IndexedMain source(read(root / "headers.c"));
  ProfileCorrespondence result;
  run(source.bytes(), source, true, result);
  require(result.astObserved && result.definitions.size() == 6 &&
              result.pairs.size() == 1,
          "only the independently direct later definition may match");
  require(result.definitions[result.pairs[0].effectiveIndex].name == "kept",
          "the direct later definition must retain correspondence");
  const auto &plain = result.definitions[effective(result, "direct_type")];
  const auto &mixed = result.definitions[effective(result, "mixed_range")];
  const auto &erased =
      result.definitions[effective(result, "erased_parameter")];
  require(
      plain.directAnchors && plain.headerMacros == Macro::Expansion,
      "ordinary macro expansion in the header disqualifies all-direct anchors");
  require(mixed.directAnchors && mixed.headerMacros == Macro::Unproven,
          "macro-produced callee with written arguments lacks an exact "
          "contiguous range");
  require(erased.directAnchors && erased.headerMacros == Macro::Expansion,
          "empty replacement still counts as header expansion");
  require(!result.definitions[effective(result, "generated")].directAnchors &&
              !result.definitions[effective(result, "renamed")].directAnchors,
          "expansion locations cannot substitute for original direct anchors");

  const IndexedMain braces(read(root / "braces.c"));
  run(braces.bytes(), braces, true, result);
  require(
      result.astObserved && result.definitions.size() == 2 &&
          result.pairs.empty() &&
          !result.definitions[effective(result, "open_macro")].directAnchors &&
          !result.definitions[effective(result, "close_macro")].directAnchors,
      "both opening and closing brace locations must be direct");
}

void incompleteSourceOrAst(const std::filesystem::path &root) {
  const IndexedMain split(read(root / "split.c"));
  require(split.index().functions.size() == 1 &&
              !split.index().diagnostics.empty(),
          "#12 must reject the branch-dependent boundary");
  ProfileCorrespondence result;
  for (const bool enabled : {true, false}) {
    run(split.bytes(), split, enabled, result);
    require(result.astObserved && result.definitions.size() == 2 &&
                result.pairs.size() == 1 &&
                paired(result, 0, effective(result, "kept")) &&
                result.definitions[effective(result, "split")].directAnchors,
            "a selected AST boundary cannot supply a missing source record");
  }
  const IndexedMain bad(read(root / "error.c"));
  run(bad.bytes(), bad, true, result);
  require(!result.astObserved && result.definitions.empty() &&
              result.pairs.empty(),
          "no partial or stale correspondence after a failed AST parse");
}

} // namespace

int main(int argc, char **argv) {
  require(argc == 2, "pass profile fixture directory");
  selectedDefinitions(argv[1]);
  physicalLocations(argv[1]);
  rejectedMacroEvidence(argv[1]);
  incompleteSourceOrAst(argv[1]);
}
