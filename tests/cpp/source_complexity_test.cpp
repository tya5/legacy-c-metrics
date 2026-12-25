#include "source_index/source_index.h"

#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <string>

namespace {

using namespace lcm;

void require(bool ok, llvm::StringRef context) {
  if (!ok) {
    std::cerr << context.str() << '\n';
    std::exit(1);
  }
}

SourceIndex fixture(const std::filesystem::path &path) {
  std::ifstream input(path, std::ios::binary);
  require(input.is_open(), "cannot open source complexity fixture");
  const std::string text{std::istreambuf_iterator<char>(input), {}};
  return indexSource(text);
}

void known(const SourceFunction &function, int64_t expected) {
  if (function.complexity.value != expected || function.complexity.failure) {
    std::cerr << function.name.value_or("") << ": expected S=" << expected;
    if (function.complexity.value)
      std::cerr << ", got S=" << *function.complexity.value;
    if (function.complexity.failure) {
      const auto &failure = *function.complexity.failure;
      std::cerr << ", failure " << static_cast<int>(failure.kind) << " at "
                << failure.range.start[0] << ':' << failure.range.start[1];
    }
    std::cerr << '\n';
    std::exit(1);
  }
}

void unknown(const SourceFunction &function, ComplexityFailureKind kind,
             Position position) {
  const auto &metric = function.complexity;
  require(!metric.value && metric.failure && metric.failure->kind == kind &&
              metric.failure->range.start == position,
          function.name.value_or("") + ": wrong S failure or physical location");
}

// Contracts here are the S scanner's own (testing.md §5, C++ unit layer)
// and are not proved by a Rust test: `all` in formula.c, choices.c,
// unknown.c, the 65th state and the 16,384th frame are proved through `lcm`
// in crates/lcm-cli/tests/source_complexity.rs, and functions/state_limit.c
// in function_loc.rs and source_metrics.rs.
void formulaAndPhysicalPoints(const std::filesystem::path &fixtures) {
  // ADR-004: every formula term, and lexical lookalikes excluded by role.
  const auto formula = fixture(fixtures / "source_complexity/formula.c");
  require(formula.functions.size() == 3, "formula: wrong function count");
  known(formula.functions[1], 14);
  known(formula.functions[2], 6);

  // ADR-001: inventory over arms, not per-configuration counts.
  const auto physical = fixture(fixtures / "source_complexity/physical.c");
  require(physical.functions.size() == 5, "physical: wrong function count");
  known(physical.functions[0], 6);
  known(physical.functions[1], 4);
  known(physical.functions[2], 2);
  const auto &first = physical.functions[3];
  const auto &second = physical.functions[4];
  require(first.name == "same" && second.name == "same" &&
              first.conditionPath != second.conditionPath &&
              first.range.start != second.range.start,
          "separate physical definitions must retain separate identities");
  known(first, 1);
  known(second, 2);
}

std::string nestedChoices(int depth, bool distinct) {
  std::string text = "void choice(int x) {\n";
  for (int i = 0; i < depth; ++i) {
    text += "#if A\nif (x) {\n#else\n";
    text += distinct ? "switch (x) {\n" : "if (x) {\n";
    text += "#endif\n";
  }
  text += "if (x) ;\n";
  for (int i = 0; i < depth; ++i)
    text += "}\n";
  return text + "}\nvoid kept(void) {}\n";
}

std::string nestedGroups(size_t depth) {
  return "int groups(void) { return " + std::string(depth, '(') + "1" +
         std::string(depth, ')') + "; }\nvoid kept(void) {}\n";
}

void operandContext(const std::filesystem::path &fixtures) {
  // Issue #15 review: GNU keywords are not ordinary expression operands.
  const auto result = fixture(fixtures / "source_complexity/operand_context.c");
  require(result.functions.size() == 4 && result.diagnostics.empty(),
          "operand context must not change proven boundaries or diagnostics");
  unknown(result.functions[0], ComplexityFailureKind::UnprovenSyntax, {2, 29});
  known(result.functions[1], 2);
  known(result.functions[2], 1);
  unknown(result.functions[3], ComplexityFailureKind::UnprovenSyntax, {15, 13});
}

void overwrittenParentExpectations() {
  // Issue #15 review: a child's result replaces its parent's operand state.
  // Seven independent choices must not produce 128 dead parent states.
  std::string text = "int grouped(void) { return\n";
  for (int i = 0; i < 7; ++i)
    text += "#if A" + std::to_string(i) + "\n!\n#endif\n(\n";
  text += "1))))))); }\nvoid kept(void) {}\n";
  const auto result = indexSource(text);
  require(result.functions.size() == 2 && result.diagnostics.empty(),
          "overwritten operand expectations must not obscure either function");
  known(result.functions[0], 1);
  known(result.functions[1], 1);
}

void independentLimits() {
  // 64 distinct S states fit (the 65th: source_complexity.rs). #12's states
  // still coalesce.
  const auto full = indexSource(nestedChoices(6, true));
  require(full.functions.size() == 2 && full.diagnostics.empty(),
          "64 states fit");
  known(full.functions[0], 8); // base + six distinct if tokens + common if

  const auto equivalent = indexSource(nestedChoices(7, false));
  require(equivalent.functions.size() == 2, "equivalent states fit");
  known(equivalent.functions[0], 16); // base + fourteen arm tokens + common if

  // The root block and return expression occupy two of the 16,384 slots
  // (one more: source_complexity.rs).
  const auto fits = indexSource(nestedGroups(16382));
  require(fits.functions.size() == 2, "16,384 slots fit");
  known(fits.functions[0], 1);

  // Saved choice entries consume slots even while scanning an empty arm.
  const auto snapshot = [](size_t depth) {
    return "int groups(void) { return " + std::string(depth, '(') +
           "\n#if A\n#endif\n1" + std::string(depth, ')') + "; }\n";
  };
  const auto entryFits = indexSource(snapshot(8189));
  require(entryFits.functions.size() == 1, "choice snapshot fits");
  known(entryFits.functions[0], 1);
  const auto entryTooLarge = indexSource(snapshot(8190));
  require(entryTooLarge.functions.size() == 1 &&
              entryTooLarge.diagnostics.empty(),
          "choice snapshot limit remains local to S");
  unknown(entryTooLarge.functions[0], ComplexityFailureKind::FrameLimit,
          {2, 1});
}

} // namespace

int main(int argc, char **argv) {
  require(argc == 2, "pass tests/fixtures/c path");
  formulaAndPhysicalPoints(argv[1]);
  overwrittenParentExpectations();
  operandContext(argv[1]);
  independentLimits();
}
