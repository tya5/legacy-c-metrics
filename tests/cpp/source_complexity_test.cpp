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
    std::cerr << function.name << ": expected S=" << expected;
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
          function.name + ": wrong S failure or physical location");
}

void formulaAndPhysicalPoints(const std::filesystem::path &fixtures) {
  // ADR-004: every formula term, and lexical lookalikes excluded by role.
  const auto formula = fixture(fixtures / "source_complexity/formula.c");
  require(formula.functions.size() == 3, "formula: wrong function count");
  known(formula.functions[0], 10);
  known(formula.functions[1], 14);
  known(formula.functions[2], 6);

  const auto example = fixture(fixtures / "source_complexity/choices.c");
  require(example.pp.complexity == 2 && example.functions.size() == 1,
          "ADR-002 update: P=2 and one function");
  known(example.functions[0], 4);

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

void localUnknown(const std::filesystem::path &fixtures) {
  // ADR-001/006: unknown only affects the measured function's S.
  const auto result = fixture(fixtures / "source_complexity/unknown.c");
  require(result.functions.size() == 9 && result.lines.loc == 36 &&
              result.pp.complexity == 5 && result.diagnostics.empty(),
          "S failure must not change source-only independent results");
  struct Boundary {
    uint32_t start;
    uint32_t end;
    Position evidence;
  };
  const Boundary ambiguities[] = {
      {1, 7, {6, 5}}, {9, 19, {16, 9}}, {21, 29, {27, 5}}};
  for (size_t i = 0; i < 3; ++i) {
    const auto &row = ambiguities[i];
    const auto &function = result.functions[i];
    require(function.range.start == Position{row.start, 1} &&
                function.range.end == Position{row.end, 1},
            "unknown metric must not affect proven function range");
    unknown(function, ComplexityFailureKind::VaryingRole, row.evidence);
  }
  const Position unsupported[] = {
      {31, 30}, {32, 38}, {33, 37}, {34, 39}, {35, 37}};
  for (size_t i = 0; i < 5; ++i)
    unknown(result.functions[i + 3], ComplexityFailureKind::UnprovenSyntax,
            unsupported[i]);
  known(result.functions[8], 1);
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
  unknown(result.functions[0], ComplexityFailureKind::UnprovenSyntax, {2, 15});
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

void independentLimits(const std::filesystem::path &fixtures) {
  // 64 distinct S states fit; the 65th does not. #12's states still coalesce.
  const auto full = indexSource(nestedChoices(6, true));
  require(full.functions.size() == 2 && full.diagnostics.empty(),
          "64 states fit");
  known(full.functions[0], 8); // base + six distinct if tokens + common if
  const auto wide = indexSource(nestedChoices(7, true));
  require(wide.functions.size() == 2 && wide.diagnostics.empty(),
          "S state limit must not stop #12 or surface a public diagnostic");
  unknown(wide.functions[0], ComplexityFailureKind::StateLimit, {36, 1});
  known(wide.functions[1], 1);

  const auto equivalent = indexSource(nestedChoices(7, false));
  require(equivalent.functions.size() == 2, "equivalent states fit");
  known(equivalent.functions[0], 16); // base + fourteen arm tokens + common if

  // The root block and return expression occupy two of the 16,384 slots.
  const auto fits = indexSource(nestedGroups(16382));
  require(fits.functions.size() == 2, "16,384 slots fit");
  known(fits.functions[0], 1);
  const auto deep = indexSource(nestedGroups(16383));
  require(deep.functions.size() == 2 && deep.diagnostics.empty(),
          "S frame limit must not stop #12 or surface a public diagnostic");
  unknown(deep.functions[0], ComplexityFailureKind::FrameLimit, {1, 16409});
  known(deep.functions[1], 1);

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

  const auto structural = fixture(fixtures / "functions/state_limit.c");
  require(structural.functions.size() == 1 && structural.lines.loc == 73 &&
              structural.diagnostics.size() == 1 &&
              llvm::StringRef(structural.diagnostics[0].code) ==
                  "source_structure_state_limit",
          "the existing #12 limit is unchanged");
  known(structural.functions[0], 1);
}

} // namespace

int main(int argc, char **argv) {
  require(argc == 2, "pass tests/fixtures/c path");
  formulaAndPhysicalPoints(argv[1]);
  localUnknown(argv[1]);
  overwrittenParentExpectations();
  operandContext(argv[1]);
  independentLimits(argv[1]);
}
