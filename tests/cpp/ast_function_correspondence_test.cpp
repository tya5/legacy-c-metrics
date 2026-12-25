#include "function_correspondence/correspondence.h"
#include "profile/profile_analysis.h"

#include <algorithm>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <set>

// Real-frontend S<->E correspondence (#21) through the public profile
// analysis (ADR-016). Fixture contracts: tests/fixtures/c/profile/
// correspondence/README.md.

namespace {

using namespace lcm;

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

ProfileAnalysis run(const std::filesystem::path &file, const IndexedMain &main,
                    bool enabled) {
  return analyzeProfile(
      {file.string(),
       file.parent_path().string(),
       {"clang", "--target=x86_64-unknown-linux-gnu",
        enabled ? "-DENABLE=1" : "-DENABLE=0", "-c", file.string()},
       {}},
      main);
}

// Paired with an E function: E counts, or E withheld as inexact.
bool matched(const SourceEffect &effect) {
  const auto *reason = std::get_if<EffectiveUnavailable>(&effect.value);
  return effect.name &&
         (!reason || *reason == EffectiveUnavailable::UnresolvedEffectiveStructure);
}

bool is(const SourceEffect &effect, EffectiveUnavailable reason) {
  const auto *actual = std::get_if<EffectiveUnavailable>(&effect.value);
  return actual && *actual == reason && !effect.name;
}

std::set<std::string> effectiveOnly(const ProfileAnalysis &result) {
  std::set<std::string> names;
  for (const auto &function : result.effectiveOnly)
    names.insert(function.name);
  return names;
}

void selectedDefinitions(const std::filesystem::path &root) {
  const auto file = root / "arms.c";
  const IndexedMain source(read(file));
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
    const auto result = run(file, source, enabled);
    require(result.complete() && result.effectiveOnly.empty(),
            "one active definition per name, no prototype candidate");
    require(matched(result.source[enabled ? 0 : 1]) &&
                is(result.source[enabled ? 1 : 0],
                   EffectiveUnavailable::NotApplicable),
            "match only the selected physical arm, without using names as a "
            "key; the skipped arm is not applicable");
    require(matched(result.source[2]),
            "selecting a body macro or another arm does not affect the "
            "definition identity");
    require(matched(result.source[3]),
            "a failed S measurement is not a failed definition match");
  }
}

void physicalLocations(const std::filesystem::path &root) {
  const auto file = root / "physical.c";
  const IndexedMain source(read(file));
  const auto result = run(file, source, true);
  require(result.source.size() == 2 && matched(result.source[0]) &&
              matched(result.source[1]) && result.effectiveOnly.empty(),
          "CRLF, phase-2 splices, #line and brace digraphs must match");
  require(source.index().functions[0].range.start == Position{3, 1} &&
              source.index().functions[0].range.end == Position{7, 2},
          "source physical range is not the #line file or the presumed line "
          "number");
}

void headerMacroEvidence(const std::filesystem::path &root) {
  const auto file = root / "headers.c";
  const IndexedMain source(read(file));
  const auto result = run(file, source, true);
  require(effectiveOnly(result) == std::set<std::string>{"generated"},
          "ADR-022: macro expansions in the header, the name included, do not "
          "prevent correspondence; a macro-generated body does");
  const auto &functions = source.index().functions;
  for (std::size_t i = 0; i < functions.size(); ++i) {
    require(matched(result.source[i]),
            "every source definition with written braces matches");
    require(*result.source[i].name ==
                (functions[i].name == "NAME" ? "renamed" : functions[i].name),
            "the E name is Clang's, which differs only for the macro name");
  }
  require(std::any_of(functions.begin(), functions.end(),
                      [](const auto &f) { return f.name == "NAME"; }),
          "the source index sees the written NAME definition");

  const auto bracesFile = root / "braces.c";
  const IndexedMain braces(read(bracesFile));
  const auto bracesResult = run(bracesFile, braces, true);
  require(std::none_of(bracesResult.source.begin(), bracesResult.source.end(),
                       matched) &&
              effectiveOnly(bracesResult) ==
                  std::set<std::string>{"open_macro", "close_macro"},
          "both opening and closing brace locations must be direct");
}

void incompleteSourceOrAst(const std::filesystem::path &root) {
  const auto file = root / "split.c";
  const IndexedMain split(read(file));
  require(split.index().functions.size() == 1 &&
              !split.index().diagnostics.empty(),
          "#12 must reject the branch-dependent boundary");
  for (const bool enabled : {true, false}) {
    const auto result = run(file, split, enabled);
    require(matched(result.source[0]) &&
                effectiveOnly(result) == std::set<std::string>{"split"},
            "a selected AST boundary cannot supply a missing source record");
  }
  const auto errorFile = root / "error.c";
  const IndexedMain bad(read(errorFile));
  const auto result = run(errorFile, bad, true);
  require(!result.complete() && result.effectiveOnly.empty() &&
              std::all_of(result.source.begin(), result.source.end(),
                          [](const auto &value) {
                            return is(value,
                                      EffectiveUnavailable::FrontendError);
                          }),
          "no partial or stale correspondence after a failed AST parse");
}

} // namespace

int main(int argc, char **argv) {
  require(argc == 2, "pass profile fixture directory");
  selectedDefinitions(argv[1]);
  physicalLocations(argv[1]);
  headerMacroEvidence(argv[1]);
  incompleteSourceOrAst(argv[1]);
}
