#include "function_correspondence/complexity.h"
#include "function_correspondence/correspondence.h"
#include "preprocessor/conditional_evidence.h"
#include "preprocessor/profile_trace.h"

#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <utility>

namespace {
using namespace lcm;

void require(bool passed, const char *message) {
  if (!passed) {
    std::cerr << message << '\n';
    std::exit(1);
  }
}

std::string read(const std::filesystem::path &path) {
  std::ifstream file(path, std::ios::binary);
  require(file.is_open(), "cannot read existing correspondence fixture");
  return {std::istreambuf_iterator<char>(file), {}};
}

ProfileComplexity run(const IndexedMain &source, llvm::StringRef effective,
                      bool enabled = false) {
  BuildProfile profile;
  profile.target = "x86_64-unknown-linux-gnu";
  profile.directory = "/project";
  profile.mainPath = "main.c";
  profile.mainContent = effective;
  profile.files = {{profile.mainPath, effective}};
  profile.macros = {{"ENABLE", enabled ? "1" : "0"}};
  ProfileComplexity result;
  const auto trace = traceProfile(profile, source, result);
  // Only a test oracle. The aggregation never reads or reparses this JSON.
  require(trace == traceProfile(profile), "internal channel changed the trace");
  return result;
}

const EffectiveComplexity &matched(const ProfileComplexity &result,
                                   std::size_t source) {
  const auto at = result.source.at(source).effectiveIndex;
  require(at.has_value(), "expected a proved matching definition");
  return result.effective.at(*at).evidence;
}

void counts(const EffectiveComplexity &e, int64_t source, int64_t macro,
            int64_t generated = 0, int64_t unresolved = 0) {
  require(e.observed && e.observed->source == source &&
              e.observed->macroBody == macro &&
              e.observed->builtinOrGenerated == generated &&
              e.observed->unresolved == unresolved &&
              e.observed->total() == source + macro + generated + unresolved,
          "wrong observed origin counts");
}

using llvm::StringRef;
using llvm::json::Array;
using llvm::json::Object;

bool at(const Object *point, StringRef path, int64_t line, int64_t column) {
  if (!point || point->getString("kind") != "file" ||
      point->getString("path") != path)
    return false;
  const auto *position = point->getArray("position");
  return position && *position == Array{line, column};
}

// Find one observation by physical location, never by a macro/function name or
// by callback order. A missing or duplicate location fails this fixture.
template <typename Predicate>
const Object &unique(const Array &items, Predicate predicate) {
  const Object *found = nullptr;
  for (const auto &item : items)
    if (const auto *object = item.getAsObject(); object && predicate(*object)) {
      require(!found, "duplicate active/macro golden observation");
      found = object;
    }
  require(found, "missing active/macro golden observation");
  return *found;
}

const Object *start(const Object *range) {
  return range ? range->getObject("start") : nullptr;
}

constexpr StringRef mainPath = "/project/main.c";
constexpr StringRef headerPath = "/project/branch.h";

void checkCondition(const Array &events, int64_t line, StringRef directive,
                    StringRef evaluation) {
  const auto &event = unique(events, [&](const Object &item) {
    return item.getString("kind") == "condition" &&
           at(item.getObject("location"), mainPath, line, 2);
  });
  require(event.getString("directive") == directive &&
              event.getString("evaluation") == evaluation,
          "wrong Clang condition evaluation at physical directive");
}

const Object &observedDefinition(const Array &functions, int64_t declaration,
                                 StringRef name) {
  const auto &fn = unique(functions, [&](const Object &item) {
    return at(item.getObject("name_location"), mainPath, declaration, 5);
  });
  require(fn.getString("name") == name && fn.getArray("points"),
          "wrong AST definition at physical name token");
  return fn;
}

bool refersToObservedDefinition(const ProfileComplexity &result,
                                std::size_t sourceRow, const Object &observed) {
  const auto ref = result.source.at(sourceRow).effectiveIndex;
  const auto name = observed.getString("name");
  return ref && *ref < result.effective.size() && name &&
         StringRef(result.effective[*ref].name) == *name;
}

const Object &ifPoint(const Array &observed, int64_t line) {
  return unique(observed, [&](const Object &point) {
    return point.getString("kind") == "if" &&
           at(point.getObject("expansion"), mainPath, line, 3);
  });
}

void checkDirect(const Array &observed, int64_t line) {
  const auto &point = ifPoint(observed, line);
  const auto *frames = point.getArray("frames");
  require(point.getString("origin") == "source_file" &&
              point.getString("activation") == "selected_conditional_arm" &&
              at(point.getObject("spelling"), mainPath, line, 3) && frames &&
              frames->empty(),
          "direct if must retain main spelling and conditional activation");
}

void checkExpansion(const Array &events, const Array &observed, int64_t line,
                    StringRef activation) {
  const auto &point = ifPoint(observed, line);
  const auto *frames = point.getArray("frames");
  require(point.getString("origin") == "macro_replacement" &&
              point.getString("activation") == activation &&
              at(point.getObject("spelling"), headerPath, 1, 18) && frames &&
              frames->size() == 2,
          "macro-produced if must retain header spelling and two frames");
  const auto *innerFrame = (*frames)[0].getAsObject();
  const auto *outerFrame = (*frames)[1].getAsObject();
  require(innerFrame && outerFrame &&
              innerFrame->getString("kind") == "replacement" &&
              outerFrame->getString("kind") == "replacement" &&
              at(innerFrame->getObject("caller_spelling"), headerPath, 2, 17) &&
              at(outerFrame->getObject("caller_spelling"), mainPath, line, 3),
          "wrong inner/outer AST expansion ancestry");

  const auto &outer = unique(events, [&](const Object &event) {
    return event.getString("kind") == "macro_expansion" &&
           at(start(event.getObject("invocation")), mainPath, line, 3);
  });
  const auto *outerCallers = outer.getArray("callers");
  require(outer.getString("name") == "WRAP" &&
              at(outer.getObject("definition"), headerPath, 2, 9) &&
              outerCallers && outerCallers->empty(),
          "outer invocation must resolve to the written WRAP definition");

  const auto &inner = unique(events, [&](const Object &event) {
    const auto *callers = event.getArray("callers");
    return event.getString("kind") == "macro_expansion" &&
           at(start(event.getObject("invocation")), headerPath, 2, 17) &&
           callers && callers->size() == 1 &&
           at(start((*callers)[0].getAsObject()), mainPath, line, 3);
  });
  require(inner.getString("name") == "INNER" &&
              at(inner.getObject("definition"), headerPath, 1, 9),
          "nested invocation must resolve to the written INNER definition");
}

using ArmKind = ConditionalArmKind;
using Evaluation = ConditionalEvaluation;
using Selection = ConditionalSelection;

unsigned offset(llvm::StringRef bytes, llvm::StringRef marker) {
  const auto at = bytes.find(marker);
  require(at != llvm::StringRef::npos, "missing conditional fixture marker");
  return static_cast<unsigned>(at);
}

void checkArm(const ProfileConditionalEvidence &evidence, unsigned directive,
              unsigned opening, ArmKind kind,
              std::optional<Evaluation> evaluation, Selection selection) {
  unsigned matches = 0;
  for (const auto &arm : evidence.arms)
    if (arm.directive == directive) {
      ++matches;
      require(arm.opening == opening && arm.kind == kind &&
                  arm.evaluation == evaluation && arm.selection == selection,
              "wrong typed observation at physical conditional directive");
    }
  require(matches == 1, "expected one observed physical conditional arm");
}

void checkSkip(const ProfileConditionalEvidence &evidence, unsigned begin,
               unsigned stop, unsigned opening) {
  unsigned matches = 0;
  for (const auto &skip : evidence.skips)
    if (skip.begin == begin && skip.stop == stop) {
      ++matches;
      require(skip.end > stop && skip.opening == opening,
              "skipped range must extend past its stop keyword");
    }
  require(matches == 1, "wrong physical start/stop for Clang skip callback");
}

bool hasEnd(const ProfileConditionalEvidence &evidence, unsigned opening,
            unsigned directive) {
  for (const auto &end : evidence.ends)
    if (end.opening == opening && end.directive == directive)
      return true;
  return false;
}

// Audit the 18.1.8 callback semantics against the #49 physical fixture. No
// source condition is evaluated by this oracle and no unreported arm is added.
void checkConditionalGolden(const ProfileConditionalEvidence &evidence,
                            llvm::StringRef bytes, char mode, bool aux) {
  require(evidence.run == ConditionalRun::Completed,
          "expected a clean conditional observation, not a prefix");
  const auto first = offset(bytes, "#if MODE") + 1;
  const auto elif = offset(bytes, "#elif MODE") + 1;
  const auto otherwise = offset(bytes, "#else") + 1;
  const auto end = offset(bytes, "#endif\nint independent") + 1;
  const auto otherGroup = offset(bytes, "#if AUX") + 1;
  const auto otherEnd = offset(bytes, "#endif\n  WRAP") + 1;
  checkArm(evidence, first, first, ArmKind::If,
           mode == '1' ? Evaluation::True : Evaluation::False,
           mode == '1' ? Selection::Selected : Selection::NotSelected);
  checkArm(evidence, elif, first, ArmKind::Elif,
           mode == '1'   ? Evaluation::NotEvaluated
           : mode == '2' ? Evaluation::True
                         : Evaluation::False,
           mode == '2' ? Selection::Selected : Selection::NotSelected);
  checkArm(evidence, otherGroup, otherGroup, ArmKind::If,
           aux ? Evaluation::True : Evaluation::False,
           aux ? Selection::Selected : Selection::NotSelected);
  if (mode == '1') {
    checkSkip(evidence, elif - 1, end, first);
    // The raw skip passes over #else but Clang sends no Else callback here.
    // Its classification is unknown, not inferred from the skipped span.
    for (const auto &arm : evidence.arms)
      require(arm.directive != otherwise, "unreported else was synthesized");
  } else if (mode == '2') {
    checkSkip(evidence, first - 1, elif, first);
    checkArm(evidence, otherwise, first, ArmKind::Else, std::nullopt,
             Selection::NotSelected);
    checkSkip(evidence, otherwise - 1, end, first);
  } else {
    checkArm(evidence, otherwise, first, ArmKind::Else, std::nullopt,
             Selection::Selected);
    checkSkip(evidence, first - 1, otherwise, first);
  }
  if (!aux)
    checkSkip(evidence, otherGroup - 1, otherEnd, otherGroup);
  require(
      evidence.arms.size() == (mode == '1' ? 3u : 4u) &&
          evidence.skips.size() == (mode == '2' ? 2u : 1u) + (aux ? 0u : 1u) &&
          evidence.ends.size() == 2 && hasEnd(evidence, first, end) &&
          hasEnd(evidence, otherGroup, otherEnd),
      "wrong main callback inventory for the specific fixture (not a ledger)");
}

llvm::json::Object
observeConditional(llvm::StringRef bytes, ProfileConditionalEvidence &evidence,
                   llvm::StringRef target = "x86_64-unknown-linux-gnu") {
  const IndexedMain source(bytes.str());
  BuildProfile profile;
  profile.target = target.str();
  profile.directory = "/project";
  profile.mainPath = "main.c";
  profile.mainContent = source.bytes();
  profile.files = {
      {profile.mainPath, source.bytes()},
      {"branch.h", "#if 0\n#error skipped header\n#else\n#endif\n"}};
  profile.macros = {{"FLAG", "1"}};
  ProfileComplexity result;
  const auto trace = traceProfile(profile, source, result, evidence);
  require(trace == traceProfile(profile),
          "conditional handoff changed old JSON");
  return trace;
}

void conditionalBoundariesAndPrefix() {
  ProfileConditionalEvidence evidence;
  constexpr llvm::StringRef nested = "#include \"branch.h\"\n#ifdef FLAG\n#if "
                                     "0\n#if 1\n#error skipped\n#endif\n"
                                     "#endif\n#ifndef ABSENT\n#endif\n#endif\n";
  const auto clean = observeConditional(nested, evidence);
  require(clean.getString("status") == "complete" &&
              evidence.run == ConditionalRun::Completed &&
              evidence.arms.size() == 3 && evidence.ends.size() == 3 &&
              evidence.skips.size() == 1,
          "header and unreported nested directives must not enter the main "
          "channel");
  const auto outer = offset(nested, "#ifdef FLAG") + 1;
  const auto inner = offset(nested, "#if 0") + 1;
  const auto missing = offset(nested, "#ifndef ABSENT") + 1;
  checkArm(evidence, outer, outer, ArmKind::Ifdef, Evaluation::True,
           Selection::Selected);
  checkArm(evidence, inner, inner, ArmKind::If, Evaluation::False,
           Selection::NotSelected);
  checkArm(evidence, missing, missing, ArmKind::Ifndef, Evaluation::True,
           Selection::Selected);
  checkSkip(evidence, inner - 1, offset(nested, "#endif\n#ifndef") + 1, inner);

  // GNU17 Clang accepts #elifdef as an extension. Its evaluated callback
  // supplies no IfLoc and it is outside this channel's supported arm family.
  constexpr llvm::StringRef extension =
      "#if 0\n#elifdef FLAG\nint kept;\n#endif\n";
  const auto extended = observeConditional(extension, evidence);
  require(extended.getString("status") == "complete" &&
              evidence.run == ConditionalRun::Completed &&
              evidence.arms.size() == 1 && evidence.skips.size() == 1 &&
              evidence.skips.front().stop ==
                  offset(extension, "#elifdef") + 1 &&
              !evidence.skips.front().opening,
          "a clean but unwitnessed skip stop is not inferred from its text");
  checkArm(evidence, 1, 1, ArmKind::If, Evaluation::False, Selection::Unknown);

  constexpr llvm::StringRef interrupted = "#if 1\n#endif\n#if 0\nno endif\n";
  const auto interruptTrace = observeConditional(interrupted, evidence);
  require(interruptTrace.getString("pp_status") == "partial" &&
              evidence.run == ConditionalRun::Prefix &&
              evidence.arms.size() == 2 && evidence.ends.size() == 1 &&
              evidence.skips.size() == 1,
          "unterminated skip must leave existing observations as a prefix");
  checkArm(evidence, 1, 1, ArmKind::If, Evaluation::True, Selection::Selected);
  const auto unproved = offset(interrupted, "#if 0") + 1;
  checkArm(evidence, unproved, unproved, ArmKind::If, Evaluation::False,
           Selection::Unknown);
  const auto &eof = evidence.skips.front();
  require(
      eof.begin == unproved - 1 && eof.stop == interrupted.size() &&
          eof.end == eof.stop && !eof.opening,
      "EOF skip observed before the diagnostic is raw, not a group boundary");

  constexpr llvm::StringRef sema = "#if 1\nint kept;\n#endif\n"
                                   "int bad = undeclared;\n#if 1\n#endif\n";
  const auto bad = observeConditional(sema, evidence);
  require(bad.getString("status") == "partial" &&
              bad.getString("pp_status") == "complete" &&
              evidence.run == ConditionalRun::Prefix &&
              evidence.arms.size() == 1 && evidence.ends.size() == 1 &&
              hasEnd(evidence, 1, offset(sema, "#endif") + 1),
          "Sema error cannot turn the recorded PP prefix into a completed run");
  checkArm(evidence, 1, 1, ArmKind::If, Evaluation::True, Selection::Selected);

  observeConditional(nested, evidence, "not-a-real-target");
  require(evidence.run == ConditionalRun::NotRun && evidence.arms.empty() &&
              evidence.ends.empty() && evidence.skips.empty(),
          "target failure must reset reused output without a fabricated run");
}

// FR-004 / ADR-002: active PP evidence and spelling origin are independent.
void activeMacroGolden(const std::filesystem::path &root) {
  const IndexedMain source(read(root / "main.c"));
  const auto header = read(root / "branch.h");
  const auto checkSource = [&] {
    const auto &raw = source.index();
    require(raw.functions.size() == 4 && raw.pp.branches == 2 &&
                raw.pp.elifs == 1 && raw.pp.depth == 1 &&
                raw.pp.complexity == 4,
            "wrong fixed-main physical P or function count");
    for (std::size_t i = 0; i < raw.functions.size(); ++i) {
      const auto &fn = raw.functions[i];
      const auto declaration = static_cast<uint32_t>(3 + 6 * i);
      const auto end = i == 3 ? 27u : declaration + 4;
      const auto path = i == 3 ? std::vector<Position>{}
                               : std::vector<Position>{{declaration - 1, 1}};
      require(fn.name == (i == 3 ? "independent" : "choice") &&
                  fn.signature == (i == 3 ? "int independent ( int x )"
                                          : "int choice ( int x )") &&
                  fn.range.start == Position{declaration, 1} &&
                  fn.range.end == Position{end, 1} &&
                  fn.conditionPath == path && fn.complexity.value == 2,
              "wrong raw S or physical source identity/range");
    }
  };
  checkSource();

  struct Trial {
    const char *mode;
    const char *aux;
    std::size_t sourceRow;
    int64_t declaration;
    const char *ifResult;
    const char *elifResult;
    const char *auxResult;
    bool hasAuxPoint;
  };
  ProfileConditionalEvidence conditional;
  // MODE=1 with both AUX settings is an explicit independence contrast.
  for (const Trial trial :
       {Trial{"1", "0", 0, 3, "true", "not_evaluated", "false", false},
        Trial{"1", "1", 0, 3, "true", "not_evaluated", "true", true},
        Trial{"2", "0", 1, 9, "false", "true", "false", false},
        Trial{"3", "1", 2, 15, "false", "false", "true", true}}) {
    BuildProfile profile;
    profile.target = "x86_64-unknown-linux-gnu";
    profile.directory = "/project";
    profile.mainPath = "main.c";
    profile.mainContent = source.bytes();
    profile.files = {{profile.mainPath, source.bytes()}, {"branch.h", header}};
    profile.macros = {{"MODE", trial.mode}, {"AUX", trial.aux}};
    ProfileComplexity result;
    const auto trace = traceProfile(profile, source, result, conditional);
    require(trace == traceProfile(profile),
            "conditional handoff changed old JSON");
    checkConditionalGolden(conditional, source.bytes(), *trial.mode,
                           trial.hasAuxPoint);
    const auto *events = trace.getArray("events");
    const auto *ast = trace.getObject("ast");
    const auto *functions = ast ? ast->getArray("functions") : nullptr;
    require(trace.getString("status") == "complete" && events && functions &&
                functions->size() == 2 && result.astObserved &&
                result.correspondenceObserved && result.source.size() == 4 &&
                result.effective.size() == 2,
            "expected two complete definitions in this single observation");
    checkCondition(*events, 2, "if", trial.ifResult);
    checkCondition(*events, 8, "elif", trial.elifResult);
    checkCondition(*events, 22, "if", trial.auxResult);
    const auto &choiceDefinition =
        observedDefinition(*functions, trial.declaration, "choice");
    const auto &choice = *choiceDefinition.getArray("points");
    checkDirect(choice, trial.declaration + 1);
    checkExpansion(*events, choice, trial.declaration + 2,
                   "selected_conditional_arm");
    const auto &independentDefinition =
        observedDefinition(*functions, 21, "independent");
    const auto &independent = *independentDefinition.getArray("points");
    if (trial.hasAuxPoint)
      checkDirect(independent, 23);
    checkExpansion(*events, independent, 25, "unconditional");

    // Both definitions were identified by physical location in this frontend,
    // and their display names are distinct. Read the existing references from
    // the physical source rows; the names only validate their destinations.
    const auto expectedTargets = [&](const ProfileComplexity &candidate) {
      return refersToObservedDefinition(candidate, trial.sourceRow,
                                        choiceDefinition) &&
             refersToObservedDefinition(candidate, 3, independentDefinition);
    };
    require(expectedTargets(result),
            "physical matches point to wrong definitions");
    counts(matched(result, trial.sourceRow), 2, 1);
    counts(matched(result, 3), trial.hasAuxPoint ? 2 : 1, 1);
    require(result.source[trial.sourceRow].effectiveIndex !=
                result.source[3].effectiveIndex,
            "the two physical matches must be distinct");
    if (trial.hasAuxPoint) {
      // The old assertions accepted this in both AUX=1 cases: all four origin
      // counts still agree and the two references still differ.
      auto swapped = result;
      std::swap(swapped.source[trial.sourceRow].effectiveIndex,
                swapped.source[3].effectiveIndex);
      counts(matched(swapped, trial.sourceRow), 2, 1);
      counts(matched(swapped, 3), 2, 1);
      require(swapped.source[trial.sourceRow].effectiveIndex !=
                      swapped.source[3].effectiveIndex &&
                  !expectedTargets(swapped),
              "equal-count reference swap must fail the destination oracle");
    }
    for (std::size_t i = 0; i < result.source.size(); ++i) {
      const auto &row = result.source[i];
      require(row.source.value == 2, "profile changed an existing S value");
      if (i != trial.sourceRow && i != 3)
        require(!row.effectiveIndex && !row.difference.value,
                "unpaired physical row got a match or a numeric difference");
    }
    checkSource();
  }
}

void differences(const std::filesystem::path &root) {
  const IndexedMain arms(read(root / "arms.c"));
  for (const bool enabled : {true, false}) {
    const auto result = run(arms, arms.bytes(), enabled);
    const auto active = enabled ? 0 : 1;
    require(result.astObserved && result.correspondenceObserved &&
                result.source.size() == 4 && result.effective.size() == 3,
            "expected two source arms and one effective arm");
    counts(matched(result, active), 1, 0);
    require(result.source[active].difference.value == 0 &&
                result.source[1 - active].source.value == 1 &&
                !result.source[1 - active].difference.value &&
                result.source[1 - active].difference.uniquePair == Gate::Failed,
            "only the selected same-named definition has a genuine zero D");
    const auto &sUnknown = result.source[3];
    require(!sUnknown.source.value && sUnknown.source.failure &&
                sUnknown.difference.uniquePair == Gate::Passed &&
                sUnknown.difference.sourceExact == Gate::Failed &&
                sUnknown.difference.effectiveExact == Gate::Passed &&
                !sUnknown.difference.value && matched(result, 3).exact() == 1,
            "S uncertainty does not erase a matched exact E");
  }
  const IndexedMain examples(R"(#define BODY(x) if (x) return 1
int negative(int x) {
  if (x == 10) return 0;
#if ENABLE
  if (x) return 1;
#else
  for (; x; --x) {}
#endif
  return 0;
}
int positive(int x) { BODY(x); return 0; }
)");
  const auto result = run(examples, examples.bytes(), true);
  counts(matched(result, 0), 3, 0);
  require(result.source[0].source.value == 4 &&
              matched(result, 0).exact() == 3 &&
              result.source[0].difference.value == -1,
          "negative D is a signed difference");
  counts(matched(result, 1), 1, 1);
  require(result.source[1].source.value == 1 &&
              matched(result, 1).exact() == 2 &&
              result.source[1].difference.value == 1,
          "positive D includes the body expansion");
}

void generatedOrigin() {
  const IndexedMain paste(R"(#define CAT(a,b) a ## b
int f(int x) { CAT(i,f) (x) {} CAT(if,) (x) {} return 0; }
)");
  const auto result = run(paste, paste.bytes());
  require(result.effective.size() == 1,
          "expected the paste fixture definition");
  counts(result.effective[0].evidence, 2, 0, 1);
  require(
      result.effective[0].evidence.exact() == 3,
      "generated point counts, distinct from directly spelled macro argument");
}

void uncertaintyAndNoPair() {
  const IndexedMain source(R"(#define DEF(name) int name(void) { return 0; }
#define MAYBE(n) sizeof(int (*)[n ? 2 : 3])
int optional(int n) { return MAYBE(n); }
int kept(int x) { if (x) return 1; return 0; }
DEF(generated)
)");
  const auto result = run(source, source.bytes());
  require(result.source.size() == 2 && result.effective.size() == 3,
          "generated definition has independent E but no written definition");
  const auto &optional = matched(result, 0);
  counts(optional, 1, 0);
  require(!optional.exact() && optional.issues.size() == 1 &&
              optional.issues[0].reason ==
                  EvaluationUncertainty::OptionalSizeofBound &&
              optional.issues[0].location &&
              optional.issues[0].location->second ==
                  source.bytes().find("MAYBE(n);") &&
              result.source[0].difference.sourceExact == Gate::Passed &&
              result.source[0].difference.effectiveExact == Gate::Failed &&
              !result.source[0].difference.value,
          "optional bound leaves a physical reason and observed base, no exact "
          "E/D");
  require(matched(result, 1).exact() == 2 &&
              result.source[1].difference.value == 0,
          "neighbor is unaffected");
  unsigned unmatched = 0;
  for (std::size_t i = 0; i < result.effective.size(); ++i)
    if (i != result.source[0].effectiveIndex &&
        i != result.source[1].effectiveIndex) {
      require(result.effective[i].name == "generated" &&
                  result.effective[i].evidence.exact() == 1,
              "generated E was dropped");
      ++unmatched;
    }
  require(unmatched == 1, "expected one independent generated E");

  const auto differentBytes = source.bytes().str() + "\n";
  const auto mismatch = run(source, differentBytes);
  require(mismatch.astObserved && mismatch.correspondenceObserved &&
              mismatch.effective.size() == 3,
          "different bytes did not invalidate independent E");
  for (const auto &row : mismatch.source)
    require(!row.effectiveIndex && row.difference.uniquePair == Gate::Failed &&
                row.difference.effectiveExact == Gate::NotEvaluated &&
                !row.difference.value,
            "different bytes must not match even with unchanged positions and "
            "names");
}

void noAstVersusEmpty() {
  const IndexedMain empty("");
  const auto ok = run(empty, empty.bytes());
  require(ok.astObserved && ok.correspondenceObserved && ok.source.empty() &&
              ok.effective.empty(),
          "observed empty TU has no function records");
  for (auto bytes :
       {"int f(void) {}\nint bad = ;\n", "int f(void) {}\n#error no\n"}) {
    const IndexedMain broken(bytes);
    const auto bad = run(broken, broken.bytes());
    require(!bad.astObserved && !bad.correspondenceObserved &&
                bad.effective.empty() && bad.source.size() == 1 &&
                bad.source[0].source.value == 1 &&
                bad.source[0].difference.astObserved == Gate::Failed &&
                bad.source[0].difference.uniquePair == Gate::NotEvaluated &&
                !bad.source[0].difference.value,
            "Clang/PP failure must not fabricate E/D or erase known S");
  }
}

void synthetic() {
  // Synthetic origins: no claim that Clang emitted an unresolved point here.
  OriginCounts origins;
  origins.add(PointOrigin::Source);
  origins.add(PointOrigin::Unresolved);
  const auto observation = summarizeEffective(origins, {});
  counts(observation, 1, 0, 0, 1);
  const auto compare =
      [&](std::optional<int64_t> source, const EffectiveComplexity &e,
          std::string_view formula = FunctionEvaluation::formula) {
        return compareComplexity(true, true, source, BranchComplexity::formula,
                                 &e, formula);
      };
  require(observation.exact() == 2 && compare(1, observation).value == 1,
          "unresolved origin alone cannot suppress exact E/D");
  struct FormulaCase {
    std::string_view source;
    std::string_view effective;
    Gate sourcePresent;
    Gate effectivePresent;
  };
  for (const auto &entry : {
           FormulaCase{{}, {}, Gate::Failed, Gate::Failed},
           FormulaCase{
               {}, FunctionEvaluation::formula, Gate::Failed, Gate::Passed},
           FormulaCase{
               BranchComplexity::formula, {}, Gate::Passed, Gate::Failed},
       }) {
    // Both exact numbers are 2. A fabricated D=0 is distinguishable from no D.
    const auto missing = compareComplexity(true, true, 2, entry.source,
                                           &observation, entry.effective);
    require(!missing.value && missing.sameFormula == Gate::NotEvaluated &&
                missing.sourceFormulaPresent == entry.sourcePresent &&
                missing.effectiveFormulaPresent == entry.effectivePresent &&
                missing.uniquePair == Gate::Passed &&
                missing.sourceExact == Gate::Passed &&
                missing.effectiveExact == Gate::Passed &&
                observation.exact() == 2,
            "an absent version disables only formula comparison and D");
  }
  const auto versions = compare(1, observation, "other-formula");
  require(!versions.value && versions.sameFormula == Gate::Failed &&
              versions.sourceFormulaPresent == Gate::Passed &&
              versions.effectiveFormulaPresent == Gate::Passed &&
              versions.sourceExact == Gate::Passed &&
              versions.effectiveExact == Gate::Passed,
          "different formula versions suppress only D");
  const auto uncertain = summarizeEffective(
      origins, {{EvaluationUncertainty::OptionalSizeofBound, std::nullopt}});
  const auto blocked = compare(std::nullopt, uncertain, "other-formula");
  require(!blocked.value && blocked.uniquePair == Gate::Passed &&
              blocked.sameFormula == Gate::Failed &&
              blocked.sourceExact == Gate::Failed &&
              blocked.effectiveExact == Gate::Failed,
          "independent failures must survive without choosing a primary cause");
  const auto noMatchEvidence =
      compareComplexity(true, false, 1, BranchComplexity::formula, nullptr,
                        FunctionEvaluation::formula);
  require(noMatchEvidence.astObserved == Gate::Passed &&
              noMatchEvidence.correspondenceObserved == Gate::Failed &&
              noMatchEvidence.uniquePair == Gate::NotEvaluated &&
              noMatchEvidence.sameFormula == Gate::NotEvaluated &&
              noMatchEvidence.sourceFormulaPresent == Gate::Passed &&
              noMatchEvidence.effectiveFormulaPresent == Gate::NotEvaluated &&
              !noMatchEvidence.value,
          "failed correspondence observation is not a proved no-pair");
  const auto absent = summarizeEffective({}, {});
  const auto empty = compare(1, absent);
  require(!absent.observed && !absent.exact() && !empty.value &&
              empty.effectiveObserved == Gate::Failed &&
              empty.effectiveExact == Gate::NotEvaluated,
          "no evidence cannot become zero E");
}

} // namespace

int main(int argc, char **argv) {
  require(argc == 3, "pass both profile fixture directories");
  differences(argv[1]);
  generatedOrigin();
  uncertaintyAndNoPair();
  noAstVersusEmpty();
  synthetic();
  activeMacroGolden(argv[2]);
  conditionalBoundariesAndPrefix();
}
