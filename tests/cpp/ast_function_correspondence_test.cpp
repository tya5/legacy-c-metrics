#include "function_correspondence/correspondence.h"
#include "profile/profile_analysis.h"

#include <algorithm>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <memory>
#include <stdexcept>

// Real-frontend S<->E correspondence (#21) through the public profile
// analysis (ADR-016). Fixture contracts: tests/fixtures/c/profile/
// correspondence/README.md. Only contracts no Rust test proves are here:
// arm selection, body macros, header macros, macro names and macro braces
// are proved through the engine in crates/lcm-cpp-bridge/tests/
// profile_analysis.rs and through `lcm` in crates/lcm-cli/tests/
// effective_command.rs.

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
       {},
       file.parent_path().string()},
      main);
}

// Paired with one E function: E counts, or E withheld as inexact.
bool matched(const FunctionEffect &effect) {
  const auto *reason = std::get_if<EffectiveUnavailable>(&effect.value);
  return effect.definitions.size() == 1 &&
         (!reason || *reason == EffectiveUnavailable::UnresolvedEffectiveStructure);
}

bool is(const FunctionEffect &effect, EffectiveUnavailable reason) {
  const auto *actual = std::get_if<EffectiveUnavailable>(&effect.value);
  return actual && *actual == reason && effect.definitions.empty();
}

void selectedDefinitions(const std::filesystem::path &root) {
  const auto file = root / "arms.c";
  const IndexedMain source(read(file));
  require(source.index().functions.size() == 3,
          "expected both physical arms and undecided_s");
  require(source.index().functions[0].conditionPath ==
                  std::vector<Position>{{2, 1}} &&
              source.index().functions[1].conditionPath ==
                  std::vector<Position>{{4, 1}},
          "use the original #12 condition paths");
  require(!source.index().functions[2].complexity.value &&
              source.index().functions[2].complexity.failure,
          "undecided_s: the statement expression leaves S unknown");
  for (const bool enabled : {true, false}) {
    const auto result = run(file, source, enabled);
    require(result.complete() && result.effectiveOnly.empty(),
            "the prototype is no candidate");
    require(matched(result.source[enabled ? 0 : 1]) &&
                is(result.source[enabled ? 1 : 0],
                   EffectiveUnavailable::NotApplicable),
            "the prototype does not stand for the selected definition");
    require(matched(result.source[2]),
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

// ADR-025 R2: `split` has one `{` and a `}` in each arm, so it is two source
// functions, one per (`{`, `}`) pair. The AST of each profile sees one of them,
// by its own braces; the other is not applicable there.
void alternativeEnds(const std::filesystem::path &root) {
  const auto file = root / "split.c";
  const IndexedMain split(read(file));
  require(split.index().functions.size() == 3 &&
              split.index().diagnostics.empty(),
          "one source function per closing brace");
  for (const bool enabled : {true, false}) {
    const auto result = run(file, split, enabled);
    require(result.complete() && result.effectiveOnly.empty(),
            "the AST function pairs with a source function");
    require(matched(result.source[enabled ? 0 : 1]) &&
                is(result.source[enabled ? 1 : 0],
                   EffectiveUnavailable::NotApplicable),
            "the other pair is not the definition of this profile");
    require(matched(result.source[2]), "an independent function matches");
  }
}

// ADR-025 R2: `#if ENABLE` without `#else` closes `out` early and starts
// `out_opt`; the shared `}` closes `out_opt`, or `out` when ENABLE is 0 (the
// unwritten false side). Three pairs: the AST of each profile sees the ones its
// arms form, and the third is not applicable there, although its head, `{` and
// `}` are all in code the profile compiles (the lwIP ip4_output_if form).
void optionalTail(const std::filesystem::path &root) {
  const auto file = root / "optional_tail.c";
  const IndexedMain source(read(file));
  require(source.index().functions.size() == 4 &&
              source.index().diagnostics.empty(),
          "three pairs and an independent function");
  for (const bool enabled : {true, false}) {
    const auto result = run(file, source, enabled);
    require(result.complete() && result.effectiveOnly.empty(),
            "every AST function pairs with a source function");
    // [0] out up to the `}` in the arm, [1] out to the last `}`,
    // [2] out_opt, [3] kept.
    require(matched(result.source[enabled ? 0 : 1]) &&
                matched(result.source[3]),
            "the pairs this profile forms match");
    require(is(result.source[enabled ? 1 : 0],
               EffectiveUnavailable::NotApplicable),
            "the pair of the other profile is not applicable");
    require(enabled ? matched(result.source[2])
                    : is(result.source[2], EffectiveUnavailable::NotApplicable),
            "out_opt exists only with ENABLE");
  }
}

void failedAst(const std::filesystem::path &root) {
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

bool withheld(const FileEffects &effects, std::size_t functions) {
  return effects.source.size() == functions &&
         std::all_of(effects.source.begin(), effects.source.end(),
                     [](const auto &value) {
                       return is(value, EffectiveUnavailable::InternalError);
                     }) &&
         effects.effectiveOnly.empty() && !effects.unresolvedExpansions &&
         !effects.macros && !effects.references && !effects.records;
}

bool oneInternalError(const ProfileAnalysis &result, const char *message) {
  return result.diagnostics.size() == 1 &&
         result.diagnostics[0].code == ProfileDiagnosticCode::InternalError &&
         result.diagnostics[0].error &&
         result.diagnostics[0].message == message;
}

// ADR-089: an exception out of the analysis withholds E of the main file and
// of the headers read, and drops the effects given before it.
void internalErrors(const std::filesystem::path &root) {
  const auto file = root / "arms.c";
  const IndexedMain main(read(file));
  // The engine itself, before the parse: no header was read.
  const auto unparsed = analyzeProfile({file.string(),
                                        root.string(),
                                        {"clang", "-c", file.string()},
                                        {},
                                        (root / "missing").string()},
                                       main);
  require(oneInternalError(unparsed, "cannot identify the root directory") &&
              withheld(unparsed, 3) && unparsed.headers.empty() &&
              !unparsed.readsComplete,
          "an error before the parse withholds the main file");

  const auto measured = run(file, main, true);
  const auto afterTheParse = containingInternalError(
      main, [&](UnitAnalysis &unit) {
        unit.headers->push_back(
            {"/h.h", "00",
             std::make_unique<IndexedMain>("static int h(void) { return 0; }\n")});
        unit.result = measured;
        unit.result.headers.push_back({"/h.h", "00", {}});
        throw std::logic_error("broken");
      });
  require(oneInternalError(afterTheParse, "broken") &&
              withheld(afterTheParse, 3) && afterTheParse.headers.size() == 1 &&
              // ADR-093: the parse ran to its end.
              afterTheParse.readsComplete &&
              afterTheParse.headers[0].path == "/h.h" &&
              withheld(afterTheParse.headers[0].effects, 1),
          "an error after the parse withholds every file the unit read");

  bool escaped = false;
  try {
    containingInternalError(main, [](UnitAnalysis &unit) {
      unit.headers.reset();
      throw std::logic_error("broken");
    });
  } catch (const std::logic_error &) {
    escaped = true;
  }
  require(escaped, "a unit whose headers are not known is not contained");
}

} // namespace

int main(int argc, char **argv) {
  require(argc == 2, "pass profile fixture directory");
  selectedDefinitions(argv[1]);
  physicalLocations(argv[1]);
  alternativeEnds(argv[1]);
  optionalTail(argv[1]);
  failedAst(argv[1]);
  internalErrors(argv[1]);
}
