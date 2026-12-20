#include "function_correspondence/complexity.h"
#include "function_correspondence/correspondence.h"
#include "preprocessor/profile_trace.h"
#include "preprocessor/replay_evidence.h"
#include "preprocessor/replay_qualification.h"
#include "preprocessor/restricted_profile.h"

#include "clang/Basic/DiagnosticLex.h"
#include "clang/Lex/HeaderMapTypes.h"

#include <algorithm>
#include <array>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>

namespace {
using namespace lcm;
using llvm::StringRef;

void require(bool ok, const char *message) {
  if (!ok) {
    std::cerr << message << '\n';
    std::exit(1);
  }
}

template <typename Reason>
std::size_t countFindings(const std::vector<ReplayFinding<Reason>> &findings,
                          Reason reason) {
  return std::count_if(
      findings.begin(), findings.end(),
      [reason](const auto &finding) { return finding.reason == reason; });
}

using Exclusion = ReplayExclusion;
using Gap = ReplayProofGap;
using State = ReplayQualificationState;

BuildProfile profile(StringRef source, StringRef header = "") {
  BuildProfile result;
  result.target = "x86_64-unknown-linux-gnu";
  result.directory = "/project";
  result.mainPath = "src/main.c";
  result.mainContent = source;
  result.includeRoots = {"inc"};
  result.files = {{result.mainPath, source}, {"inc/h.h", header}};
  return result;
}

std::string absentAbsolute() {
  auto input = profile("");
  input.directory = "/not-mounted";
  return input.nativePath("no-replay-dependency.h");
}

bool at(const std::optional<ReplayPhysicalPoint> &point, StringRef path,
        std::size_t offset) {
  return point && point->path == path && point->byteOffset == offset;
}

void checkClean(const llvm::json::Object &trace,
                const ProfileReplayEvidence &evidence) {
  if (evidence.run != ReplayRun::EndedWithoutError) {
    const auto *ast = trace.getObject("ast");
    for (const auto *diagnostics :
         {trace.getArray("diagnostics"), ast->getArray("diagnostics")})
      for (const auto &diagnostic : *diagnostics)
        llvm::errs() << diagnostic << '\n';
  }
  require(trace.getString("status") == StringRef("complete") &&
              trace.getString("pp_status") == StringRef("complete") &&
              evidence.run == ReplayRun::EndedWithoutError,
          "expected error-free PP and AST run");
}

std::string literalChecks() {
  // GNU C17 folds the literal indexing in these static assertions. Read
  // every byte (including NUL) without requiring a target library builtin.
  std::string definition = "#define EQ(a,b) _Static_assert(sizeof(a) == "
                           "sizeof(b) && sizeof(b) <= 32";
  for (unsigned i = 0; i < 32; ++i) {
    const auto index = std::to_string(i);
    definition += " && (sizeof(b) <= " + index + " || (a)[" + index +
                  "] == (b)[" + index + "])";
  }
  return definition + ", #a)\n";
}

void fixedTime() {
  // Clang folds the comparisons against the actual expanded string literals.
  // A mismatched expansion is a hard AST error, not a guessed value from the
  // pre-expansion callback. Both files assert all three independently.
  const std::string source = literalChecks() + R"c(#include <h.h>
EQ(__DATE__, "Jan  2 2000");
EQ(__TIME__, "03:04:05");
EQ(WRAPPED_STAMP, "Sun Jan  2 03:04:05 2000");
)c";
  const StringRef header = R"c(#define WRAPPED_STAMP __TIMESTAMP__
EQ(__DATE__, "Jan  2 2000");
EQ(__TIME__, "03:04:05");
EQ(WRAPPED_STAMP, "Sun Jan  2 03:04:05 2000");
)c";
  const auto input = profile(source, header);
  ProfileReplayEvidence evidence;
  for (int i = 0; i < 2; ++i) {
    checkClean(traceProfile(input, evidence), evidence);
    require(evidence.sourceDateEpoch == 946782245 &&
                evidence.timeBuiltins.size() == 6 &&
                evidence.fileBuiltins.empty(),
            "fixed UTC epoch, six real uses; reused output must reset");
    constexpr std::array kinds{ReplayTimeBuiltin::Date, ReplayTimeBuiltin::Time,
                               ReplayTimeBuiltin::Timestamp};
    for (std::size_t j = 0; j < kinds.size(); ++j)
      require(evidence.timeBuiltins[j].kind == kinds[j] &&
                  evidence.timeBuiltins[j + 3].kind == kinds[j],
              "each file expands date, time and timestamp once");
    const auto &wrapper = evidence.timeBuiltins.back().invocation;
    require(at(wrapper.spelling, "/project/inc/h.h",
               header.find("__TIMESTAMP__")) &&
                at(wrapper.expansion, "/project/src/main.c",
                   source.rfind("WRAPPED_STAMP")),
            "wrapped timestamp has header spelling and main expansion");
  }
}

void lookups() {
  const auto absolute = profile("").nativePath("inc/h.h");
  const auto outside = absentAbsolute();
  const std::string source = R"c(#define H <h.h>
#include H
#if !__has_include(H) || __has_include("not-listed.h")
#error wrong relative probe
#endif
#include "../inc/h.h"
#if !__has_include("../inc/h.h") || __has_include("../../no-replay-dependency.h")
#error wrong parent probe
#endif
#if 0
#include "inactive.h"
#if __has_include("inactive-probe.h")
#endif
#endif
)c" + std::string("#include \"") +
                             absolute + "\"\n#if !__has_include(\"" + absolute +
                             "\") || __has_include(\"" + outside +
                             "\")\n#error wrong absolute probe\n#endif\n";
  ProfileReplayEvidence evidence;
  const auto input = profile(source, "#pragma once\n");
  const auto trace = traceProfile(input, evidence);
  checkClean(trace, evidence);
  require(
      trace == traceProfile(input),
      "opt-in leaves existing trace unchanged without time-dependent input");
  const auto &records = evidence.lookups;
  require(records.size() == 9,
          "include/probe count excludes inactive directives");
  const auto &relative = records[0];
  const auto &probe = records[1];
  require(relative.kind == ReplayLookupKind::Include && relative.angled &&
              relative.lookupName == "h.h" &&
              relative.resolvedPath == "/project/inc/h.h" &&
              !relative.path.rooted && !relative.path.drivePrefixed &&
              !relative.path.uncLike && !relative.path.backslash &&
              !relative.path.parentComponent &&
              at(relative.directive, "/project/src/main.c",
                 source.find("#include")) &&
              at(relative.operand.expansion, "/project/src/main.c",
                 source.find("#include H") + 9),
          "macro include resolves a relative angle name with physical anchor");
  require(probe.kind == ReplayLookupKind::HasInclude &&
              probe.lookupName == "h.h" && probe.angled && probe.resolvedPath &&
              !probe.directive &&
              at(probe.operand.expansion, "/project/src/main.c",
                 source.find("__has_include(H)") + 14),
          "macro probe records operand provenance rather than an include");
  require(records[2].kind == ReplayLookupKind::HasInclude &&
              records[2].lookupName == "not-listed.h" &&
              !records[2].resolvedPath && !records[2].path.parentComponent,
          "ordinary missing probe is observed without a PP error");
  for (auto i : {3u, 4u, 5u})
    require(records[i].path.parentComponent && !records[i].path.rooted &&
                !records[i].path.drivePrefixed &&
                records[i].resolvedPath.has_value() == (i != 5),
            "parent components are flagged independently of VFS resolution");
  require(records[3].kind == ReplayLookupKind::Include &&
              records[4].kind == ReplayLookupKind::HasInclude &&
              records[5].kind == ReplayLookupKind::HasInclude,
          "separate include and probe observations for parent paths");
  for (auto i : {6u, 7u, 8u})
    require((records[i].path.rooted || records[i].path.drivePrefixed) &&
                !records[i].path.parentComponent &&
                records[i].resolvedPath.has_value() == (i != 8),
            "absolute lookup is flagged even on success in the VFS");
  require(records[6].kind == ReplayLookupKind::Include &&
              records[7].kind == ReplayLookupKind::HasInclude &&
              records[8].kind == ReplayLookupKind::HasInclude,
          "separate include and probe observations for absolute paths");
}

void pathShapesAndProbeOnly() {
  const StringRef source = R"c(#if !__has_include(<h.h>)
#error should find the declared header
#endif
#if __has_include("C:../no.h") || __has_include("//not-mounted/no.h") || __has_include("sub\..\no.h") || __has_include("v..h")
#error unlisted shape probe
#endif
)c";
  ProfileReplayEvidence evidence;
  // Success of the probe must not lex the header body.
  checkClean(traceProfile(profile(source, "#error probe is not an include\n"),
                          evidence),
             evidence);
  const auto &records = evidence.lookups;
  require(records.size() == 5 && records[0].resolvedPath &&
              records[1].path.drivePrefixed && !records[1].path.rooted &&
              records[1].path.parentComponent && records[2].path.uncLike &&
              records[2].path.rooted && records[3].path.backslash &&
              records[3].path.parentComponent &&
              !records[4].path.parentComponent,
          "drive/UNC/backslash and complete parent components are distinct");
  for (const auto &record : records)
    require(record.kind == ReplayLookupKind::HasInclude,
            "probe is not include");
}

void prefixAndMalformed() {
  const auto absolute = absentAbsolute();
  const auto source = std::string("#include <h.h>\n#include \"") + absolute +
                      "\"\n#include \"\"\nint f(void) { return 0; }\n";
  const auto input = profile(source);
  ProfileReplayEvidence evidence;
  const auto trace = traceProfile(input, evidence);
  require(trace == traceProfile(input) &&
              evidence.run == ReplayRun::EndedWithError &&
              trace.getString("pp_status") == StringRef("partial"),
          "error run retains existing diagnostics and state");
  require(evidence.lookups.size() == 2 && evidence.lookups[0].resolvedPath &&
              evidence.lookups[1].kind == ReplayLookupKind::Include &&
              evidence.lookups[1].lookupName == absolute &&
              !evidence.lookups[1].resolvedPath,
          "observed prefix includes the failed lookup, not a fabricated "
          "malformed lookup");
  const auto malformed = traceProfile(profile("#include \"\"\n"), evidence);
  require(malformed.getString("pp_status") == StringRef("partial") &&
              evidence.run == ReplayRun::EndedWithError &&
              evidence.lookups.empty(),
          "malformed directive alone produces no lookup callback");
}

void namesAndPhysicalLocations() {
  const auto physical = profile("").nativePath("src/main.c");
  const std::string source =
      literalChecks() + R"c(EQ(__FILE__, ")c" + physical + R"c(");
#line 700 "/not-mounted/generated.c"
EQ(__FILE__, "/not-mounted/generated.c");
EQ(__FILE_NAME__, "generated.c");
#include <h.h>
EQ(HEADER_FILE, "/not-mounted/generated.c");
#undef __FILE__
#define __FILE__ "replacement"
EQ(__FILE__, "replacement");
)c";
  const StringRef header = R"c(#line 123 "<scratch space>"
EQ(__FILE__, "<scratch space>");
EQ(__BASE_FILE__, "/not-mounted/generated.c");
#define HEADER_FILE __FILE__
)c";
  ProfileReplayEvidence evidence;
  const auto input = profile(source, header);
  const auto trace = traceProfile(input, evidence);
  checkClean(trace, evidence);
  require(
      trace == traceProfile(input) && evidence.fileBuiltins.size() == 6 &&
          evidence.timeBuiltins.empty() && evidence.lookups.size() == 1,
      "FILE-family usage is separate from lookups and same-name user macro");
  const auto &uses = evidence.fileBuiltins;
  require(uses[0].kind == ReplayFileBuiltin::File &&
              uses[1].kind == ReplayFileBuiltin::File &&
              uses[2].kind == ReplayFileBuiltin::FileName &&
              uses[3].kind == ReplayFileBuiltin::File &&
              uses[4].kind == ReplayFileBuiltin::BaseFile &&
              uses[5].kind == ReplayFileBuiltin::File,
          "distinct FILE-family events before/after line alias and in header");
  require(
      at(uses[0].invocation.spelling, "/project/src/main.c",
         source.find("__FILE__")) &&
          at(uses[1].invocation.spelling, "/project/src/main.c",
             source.find("__FILE__", source.find("#line"))) &&
          at(uses[3].invocation.spelling, "/project/inc/h.h",
             header.find("__FILE__")) &&
          at(uses[5].invocation.spelling, "/project/inc/h.h",
             header.rfind("__FILE__")) &&
          at(uses[5].invocation.expansion, "/project/src/main.c",
             source.find("HEADER_FILE")),
      "presumed names do not replace physical paths, offsets or macro origin");
}

std::string readFixture(const std::filesystem::path &path) {
  std::ifstream input(path, std::ios::binary);
  require(input.is_open(), "cannot open combined profile fixture");
  return {std::istreambuf_iterator<char>(input), {}};
}

void fixedTimeSelectsBothChannels(const std::filesystem::path &root) {
  // #32 / ADR-001/002/004: see fixture README for the hand-derived counts.
  const IndexedMain source(readFixture(root / "main.c"));
  const auto header = readFixture(root / "date_header.h");
  auto input = profile(source.bytes());
  input.files.push_back({"src/Jan  2 2000", header});
  ProfileComplexity complexity;
  ProfileReplayEvidence replay;
  checkClean(traceProfile(input, source, complexity, replay), replay);
  require(replay.sourceDateEpoch == 946782245 &&
              replay.timeBuiltins.size() == 2 && replay.lookups.size() == 2,
          "fixed epoch expands the probe and the selected include");
  const auto &probe = replay.lookups[0];
  const auto &include = replay.lookups[1];
  require(probe.kind == ReplayLookupKind::HasInclude &&
              include.kind == ReplayLookupKind::Include &&
              probe.lookupName == "Jan  2 2000" &&
              include.lookupName == probe.lookupName &&
              probe.resolvedPath == "/project/src/Jan  2 2000" &&
              include.resolvedPath == probe.resolvedPath,
          "both date-dependent operations resolve the same virtual file");
  require(complexity.astObserved && complexity.correspondenceObserved &&
              complexity.source.size() == 2 && complexity.effective.size() == 1,
          "effective definition belongs to the same selected arm");
  const auto &selected = complexity.source[0];
  const auto &inactive = complexity.source[1];
  const auto &e = complexity.effective[0].evidence;
  require(selected.effectiveIndex == 0 && selected.source.value == 1 &&
              e.exact() == 2 && e.observed->source == 1 &&
              e.observed->macroBody == 1 && selected.difference.value == 1 &&
              inactive.source.value == 2 && !inactive.effectiveIndex &&
              !inactive.difference.value,
          "only the selected same-named row pairs with the macro-derived E");
}

void combinedChannelsStayIndependent() {
  // #32: a successful absolute lookup and FILE use are evidence, not gates.
  // A false relative probe is not a missing-include diagnostic.
  const auto path = profile("").nativePath("inc/h.h");
  const std::string prefix =
      "#if __has_include(\"absent.h\")\n#error wrong probe\n#endif\n"
      "#include \"" +
      path +
      "\"\n"
      "int f(int x) { (void)__FILE__; STEP(x); return 0; }\n";
  const IndexedMain source(prefix);
  const auto input =
      profile(source.bytes(), "#define STEP(x) if (x) return 1\n");
  ProfileComplexity complexity, separateComplexity;
  ProfileReplayEvidence replay, separateReplay;
  const auto trace = traceProfile(input, source, complexity, replay);
  checkClean(trace, replay);
  require(trace == traceProfile(input) &&
              trace == traceProfile(input, source, separateComplexity) &&
              trace == traceProfile(input, separateReplay),
          "without time dependence all four entrances return the same JSON");
  require(
      replay.lookups.size() == 2 &&
          replay.lookups[0].kind == ReplayLookupKind::HasInclude &&
          !replay.lookups[0].resolvedPath &&
          replay.lookups[1].kind == ReplayLookupKind::Include &&
          (replay.lookups[1].path.rooted ||
           replay.lookups[1].path.drivePrefixed) &&
          replay.lookups[1].resolvedPath == "/project/inc/h.h" &&
          replay.fileBuiltins.size() == 1 &&
          replay.fileBuiltins[0].kind == ReplayFileBuiltin::File &&
          replay.lookups.size() == separateReplay.lookups.size() &&
          replay.lookups[1].resolvedPath ==
              separateReplay.lookups[1].resolvedPath &&
          replay.fileBuiltins.size() == separateReplay.fileBuiltins.size(),
      "combined replay retains false probe, absolute resolution and FILE use");
  require(
      complexity.astObserved && complexity.source.size() == 1 &&
          complexity.effective.size() == 1 &&
          complexity.source[0].effectiveIndex == 0 &&
          complexity.source[0].source.value == 1 &&
          complexity.source[0].difference.value == 1 &&
          complexity.effective[0].evidence.exact() == 2 &&
          complexity.source[0].difference.value ==
              separateComplexity.source.at(0).difference.value &&
          complexity.effective[0].evidence.exact() ==
              separateComplexity.effective.at(0).evidence.exact(),
      "confirmed internal values survive independent lookup and name evidence");

  // #38: do not feed this judgment back into the same session's results.
  const auto excluded = assessClosedReplay(replay);
  require(
      excluded.state() == State::Excluded && excluded.exclusions.size() == 2 &&
          countFindings(excluded.exclusions, Exclusion::NonportableLookup) ==
              1 &&
          countFindings(excluded.exclusions, Exclusion::FileMacroExpansion) ==
              1 &&
          countFindings(excluded.proofGaps, Gap::CapabilityAuditMissing) == 1 &&
          complexity.effective[0].evidence.exact() == 2 &&
          complexity.source[0].difference.value == 1,
      "absolute success and FILE expansion exclude independently of exact E/D "
      "and false probe");

  // Reuse both outputs: a late PP error retains only the new observed prefix
  // and known S, never the prior session's E, pair, or D.
  const IndexedMain broken(prefix + "#include \"absent.h\"\n");
  const auto brokenInput =
      profile(broken.bytes(), "#define STEP(x) if (x) return 1\n");
  const auto brokenTrace =
      traceProfile(brokenInput, broken, complexity, replay);
  require(
      brokenTrace == traceProfile(brokenInput) &&
          brokenTrace.getString("pp_status") == StringRef("partial") &&
          replay.run == ReplayRun::EndedWithError &&
          replay.lookups.size() == 3 &&
          replay.lookups[0].kind == ReplayLookupKind::HasInclude &&
          replay.lookups[1].resolvedPath &&
          replay.lookups[2].kind == ReplayLookupKind::Include &&
          replay.lookups[2].lookupName == replay.lookups[0].lookupName &&
          !replay.lookups[2].resolvedPath,
      "the same absent name produces a false probe and later an include error");
  require(!complexity.astObserved && !complexity.correspondenceObserved &&
              complexity.effective.empty() && complexity.source.size() == 1 &&
              complexity.source[0].source.value == 1 &&
              !complexity.source[0].effectiveIndex &&
              complexity.source[0].difference.astObserved == Gate::Failed &&
              !complexity.source[0].difference.value,
          "the PP error suppresses the healthy prefix function's E and D only");

  const auto ppFailure = assessClosedReplay(replay);
  require(
      countFindings(ppFailure.exclusions, Exclusion::FrontendError) == 1 &&
          countFindings(ppFailure.exclusions, Exclusion::NonportableLookup) ==
              1 &&
          countFindings(ppFailure.proofGaps, Gap::RetainedAstWalkNotRun) == 1,
      "PP failure, proven prefix, and unstarted AST walk keep separate "
      "findings");

  const IndexedMain illFormed(prefix + "int broken = ;\n");
  auto invalid =
      profile(illFormed.bytes(), "#define STEP(x) if (x) return 1\n");
  const auto invalidTrace =
      traceProfile(invalid, illFormed, complexity, replay);
  require(invalidTrace == traceProfile(invalid) &&
              invalidTrace.getString("pp_status") == StringRef("complete") &&
              invalidTrace.getString("status") == StringRef("partial") &&
              replay.run == ReplayRun::EndedWithError &&
              replay.lookups.size() == 2 && !complexity.astObserved &&
              complexity.effective.empty() &&
              complexity.source.at(0).source.value == 1 &&
              !complexity.source[0].difference.value,
          "a late AST error keeps PP observations, but cannot certify E/D");

  const auto astFailure = assessClosedReplay(replay);
  require(countFindings(astFailure.exclusions, Exclusion::FrontendError) == 1 &&
              countFindings(astFailure.exclusions,
                            Exclusion::NonportableLookup) == 1,
          "AST errors exclude without decoding JSON diagnostic categories");

  invalid.target = "unknown-unknown-unknown";
  const auto noTarget = traceProfile(invalid, illFormed, complexity, replay);
  require(noTarget == traceProfile(invalid) &&
              replay.run == ReplayRun::NotRun && replay.lookups.empty() &&
              !complexity.astObserved && complexity.effective.empty() &&
              complexity.source.at(0).source.value == 1 &&
              !complexity.source[0].difference.value,
          "frontend initialization failure is unobserved, not a zero result");
  const auto notRun = assessClosedReplay(replay);
  require(
      notRun.state() == State::Unproven && notRun.exclusions.empty() &&
          countFindings(notRun.proofGaps, Gap::FrontendNotRun) == 1,
      "frontend initialization failure cannot prove a target-policy decision");
}

void activePragmaStarts(const std::filesystem::path &root) {
  // #35: compare the bounded start stream against real frontend effects;
  // neither a clean run nor a start identifies the executed handler.
  using Kind = ReplayPragmaIntroducer;
  const auto bytes = readFixture(root / "main.c");
  const auto header = readFixture(root / "once.h");
  const auto withDependency = [&](StringRef main) {
    auto input = profile(main, header);
    input.files.push_back({"inc/dep.h", "#error dependency was entered\n"});
    return input;
  };
  const IndexedMain source(bytes);
  const auto input = withDependency(source.bytes());
  ProfileReplayEvidence replay;
  ProfileComplexity complexity;
  const auto trace = traceProfile(input, source, complexity, replay);
  checkClean(trace, replay);
  require(
      trace == traceProfile(input) && complexity.astObserved &&
          complexity.effective.size() == 1 &&
          complexity.effective[0].evidence.exact() == 1 &&
          complexity.source.at(0).difference.value == 0,
      "observing starts does not change normal trace or exact internal E/D");
  require(replay.lookups.size() == 2 &&
              replay.lookups[0].kind == ReplayLookupKind::Include &&
              replay.lookups[1].kind == ReplayLookupKind::Include &&
              replay.lookups[0].lookupName == "h.h" &&
              replay.lookups[1].lookupName == "h.h",
          "dependency searches have no inclusion/probe event");

  const StringRef main = "/project/src/main.c";
  const StringRef h = "/project/inc/h.h";
  const auto &starts = replay.pragmaStarts;
  require(starts.size() == 5,
          "observe active starts only, including one entered header");
  const auto direct = [&](std::size_t index, Kind kind, StringRef file,
                          std::size_t offset) {
    const auto &start = starts[index];
    return start.introducer == kind &&
           at(start.location.spelling, file, offset) &&
           at(start.location.expansion, file, offset);
  };
  require(direct(0, Kind::HashPragma, h, 0) &&
              direct(1, Kind::HashPragma, main,
                     bytes.find("#pragma GCC dependency \"dep.h\"")) &&
              direct(2, Kind::CPragmaOperator, main,
                     bytes.find("_Pragma(\"GCC diagnostic push\")")),
          "direct introducers have physical spelling and expansion");
  require(
      starts[3].introducer == Kind::CPragmaOperator &&
          at(starts[3].location.spelling, main, bytes.find("_Pragma(s)")) &&
          at(starts[3].location.expansion, main,
             bytes.find("OUTER(\"GCC dependency \\\"dep.h")) &&
          starts[4].introducer == Kind::CPragmaOperator &&
          !starts[4].location.spelling &&
          at(starts[4].location.expansion, main, bytes.find("JOIN(_Pr, agma)")),
      "macro spelling and outer expansion differ; pasted spelling is unknown");

  const auto unproven = assessClosedReplay(replay);
  require(unproven.state() == State::Unproven && unproven.exclusions.empty() &&
              countFindings(unproven.proofGaps, Gap::PragmaHandlerUnproven) ==
                  starts.size(),
          "pragma starts are unknown handlers, not exclusions or evidence of "
          "eligibility");

  const auto checkError = [&](const char *suffix, std::size_t expectedStarts) {
    const IndexedMain broken(bytes + suffix);
    const auto bad = withDependency(broken.bytes());
    const auto failed = traceProfile(bad, broken, complexity, replay);
    require(
        failed == traceProfile(bad) &&
            failed.getString("pp_status") == StringRef("partial") &&
            replay.run == ReplayRun::EndedWithError &&
            replay.pragmaStarts.size() == expectedStarts &&
            replay.lookups.size() == 2 && !complexity.astObserved &&
            complexity.effective.empty() &&
            !complexity.source.at(0).difference.value,
        "PP failure keeps the observed prefix without AST/E or new lookups");
  };
  checkError("#pragma GCC dependency \"absent.h\"\n", 6);
  require(direct(5, Kind::HashPragma, main, bytes.size()),
          "failed dependency reached the hash start before lookup");
  checkError(R"c(OUTER("GCC dependency \"absent.h\"")
)c",
             6);
  require(starts[5].introducer == Kind::CPragmaOperator &&
              at(starts[5].location.expansion, main, bytes.size()),
          "failed dependency through a macro reached the operator start");
  checkError("_Pragma(1)\n", 5);
}

void nextHeaderEvidence(const std::filesystem::path &root) {
  // #36: assert independently what the real fixture selects, which tokens
  // are known, and what the frontend does not link to a probe result.
  using Form = ReplayLookupForm;
  using Probe = ReplayProbeBuiltin;
  const auto bytes = readFixture(root / "main.c");
  const auto first = readFixture(root / "first/same.h");
  const auto second = readFixture(root / "second/same.h");
  const auto only = readFixture(root / "first/first_only.h");
  auto input = profile(bytes);
  input.includeRoots = {"first", "second"};
  input.files = {{input.mainPath, bytes},
                 {"first/same.h", first},
                 {"second/same.h", second},
                 {"first/first_only.h", only}};
  ProfileReplayEvidence replay;
  const auto trace = traceProfile(input, replay);
  checkClean(trace, replay);
  require(
      trace == traceProfile(input) && replay.lookups.size() == 7 &&
          replay.probeBuiltins.size() == 5,
      "only active include and probe operations are observed; JSON unchanged");
  const StringRef firstPath = "/project/first/same.h";
  const StringRef secondPath = "/project/second/same.h";
  const auto &lookups = replay.lookups;
  require(
      lookups[0].kind == ReplayLookupKind::Include &&
          lookups[0].form == Form::Include &&
          lookups[0].lookupName == "same.h" &&
          lookups[0].resolvedPath == firstPath &&
          at(lookups[0].directive, "/project/src/main.c", 0) &&
          lookups[6].kind == ReplayLookupKind::Include &&
          lookups[6].form == Form::IncludeNext &&
          lookups[6].lookupName == "same.h" &&
          lookups[6].resolvedPath == secondPath &&
          at(lookups[6].directive, firstPath,
             first.find("#include_next OPERAND")) &&
          !lookups[6].operand.spelling &&
          at(lookups[6].operand.expansion, firstPath,
             first.find("OPERAND", first.find("#include_next OPERAND"))),
      "directive token identifies next independently of its expanded operand");
  for (std::size_t i = 1; i <= 5; ++i)
    require(lookups[i].kind == ReplayLookupKind::HasInclude &&
                lookups[i].form == Form::Unknown && !lookups[i].directive,
            "no operator provenance is present on individual probe callbacks");
  require(
      lookups[1].lookupName == "same.h" &&
          lookups[1].resolvedPath == firstPath &&
          lookups[2].lookupName == "same.h" &&
          lookups[2].resolvedPath == secondPath &&
          lookups[3].lookupName == "first_only.h" &&
          lookups[3].resolvedPath == "/project/first/first_only.h" &&
          lookups[4].lookupName == "first_only.h" && !lookups[4].resolvedPath &&
          lookups[5].lookupName == "same.h" &&
          lookups[5].resolvedPath == firstPath,
      "PP reports distinct search results and false is not an include error");
  const auto &builtins = replay.probeBuiltins;
  require(builtins[0].kind == Probe::HasInclude &&
              builtins[1].kind == Probe::HasIncludeNext &&
              builtins[2].kind == Probe::HasInclude &&
              builtins[3].kind == Probe::HasIncludeNext &&
              builtins[4].kind == Probe::HasIncludeNext &&
              at(builtins[4].invocation.spelling, firstPath,
                 first.find("__has_include_next")) &&
              at(builtins[4].invocation.expansion, firstPath,
                 first.find("NEXT(OPERAND)")),
          "actual builtin expansion distinguishes operators, including wrapper "
          "positions");

  const auto excluded = assessClosedReplay(replay);
  require(excluded.state() == State::Excluded &&
              excluded.exclusions.size() == 4 &&
              countFindings(excluded.exclusions,
                            Exclusion::IncludeNextDirective) == 1 &&
              countFindings(excluded.exclusions,
                            Exclusion::HasIncludeNextExpansion) == 3,
          "exclude only proven next directive and builtin uses, without "
          "labeling probe rows");

  const IndexedMain indexed(bytes);
  const auto restricted = runRestrictedProfile(input, indexed);
  require(restricted.state == RestrictedProfileState::CompletedForEvidence &&
              restricted.includeEvidence.includeNextNotifications == 1 &&
              restricted.includeEvidence.importNotifications == 0 &&
              restricted.includeEvidence.hasIncludeNextExpansions == 3 &&
              restricted.replay.lookups.size() == lookups.size() &&
              restricted.replay.lookups[6].resolvedPath == secondPath &&
              restricted.complexity.source[0].difference.value == 0,
          "restricted trial preserves the two-root macro/direct selection");
  for (std::size_t i = 1; i <= 5; ++i) {
    const auto &actual = restricted.replay.lookups[i];
    require(actual.kind == ReplayLookupKind::HasInclude &&
                actual.form == Form::Unknown && !actual.directive &&
                actual.resolvedPath == lookups[i].resolvedPath,
            "restricted probe results stay independent of builtin evidence");
  }

  const auto checkError = [&](StringRef flag, std::size_t builtinCount) {
    input.macros = {{flag, "1"}};
    const auto failed = traceProfile(input, replay);
    require(
        failed == traceProfile(input) &&
            failed.getString("pp_status") == StringRef("partial") &&
            replay.run == ReplayRun::EndedWithError &&
            replay.probeBuiltins.size() == builtinCount,
        "PP errors retain observations without altering diagnostics/status");
    const auto trial = runRestrictedProfile(input, indexed);
    require(trial.state == RestrictedProfileState::FrontendError &&
                trial.replay.lookups.size() == lookups.size() &&
                trial.includeEvidence.includeNextNotifications ==
                    std::count_if(lookups.begin(), lookups.end(),
                                  [](const auto &row) {
                                    return row.form == Form::IncludeNext;
                                  }) &&
                trial.includeEvidence.hasIncludeNextExpansions ==
                    (flag == "MALFORMED_NEXT" ? 4 : 3) &&
                !trial.complexity.astObserved &&
                trial.complexity.source.size() == 1,
            "restricted next error retains the real callback prefix and S");
  };
  checkError("MALFORMED_NEXT", 6);
  require(
      builtins.back().kind == Probe::HasIncludeNext &&
          at(builtins.back().invocation.expansion, firstPath,
             first.find("NEXT(1)")) &&
          lookups.size() == 7 && lookups.back().resolvedPath == secondPath,
      "malformed builtin expansion adds an observation but no probe result");
  checkError("MISSING_NEXT", 5);
  require(lookups.size() >= 7 && lookups[6].kind == ReplayLookupKind::Include &&
              lookups[6].form == Form::IncludeNext &&
              lookups[6].lookupName == "first_only.h" &&
              !lookups[6].resolvedPath,
          "an unresolved next directive retains the proved directive kind");
}

void sourceLocationBuiltinEvidence(const std::filesystem::path &root) {
  // #37: token starts and retained Sema nodes have different guarantees.
  using Kind = ReplaySourceLocationBuiltin;
  using Walk = ReplaySourceLocationWalk;
  const auto bytes = readFixture(root / "main.c");
  const auto header = readFixture(root / "header.h");
  const IndexedMain main(bytes);
  const auto input = profile(main.bytes(), header);
  ProfileReplayEvidence replay;
  ProfileComplexity complexity, ordinary;
  const auto trace = traceProfile(input, main, complexity, replay);
  checkClean(trace, replay);
  require(trace == traceProfile(input, main, ordinary) &&
              complexity.astObserved && complexity.effective.size() == 3 &&
              complexity.effective[0].evidence.exact() == 1 &&
              complexity.effective[0].evidence.exact() ==
                  ordinary.effective.at(0).evidence.exact() &&
              complexity.source.at(0).difference.value ==
                  ordinary.source.at(0).difference.value,
          "opt-in does not change the usual JSON or internal complexity");
  const auto &evidence = replay.sourceLocation;
  const StringRef src = "/project/src/main.c";
  const StringRef hdr = "/project/inc/h.h";
  const auto contains = [](const auto &events, Kind kind, StringRef file,
                           std::size_t offset) {
    return std::any_of(events.begin(), events.end(), [&](const auto &event) {
      return event.kind == kind && at(event.invocation.expansion, file, offset);
    });
  };
  require(evidence.tokenWatcherInstalled &&
              evidence.astWalk == Walk::VisitedRetainedAst &&
              replay.fileBuiltins.empty() &&
              evidence.tokenCandidates.size() == 25 &&
              evidence.astExpressions.size() == 24,
          "typed observations are distinct from PP FILE macro expansion");
  for (const auto *events :
       {&evidence.tokenCandidates, &evidence.astExpressions}) {
    require(
        contains(*events, Kind::FileName, src,
                 bytes.find("__builtin_FILE_NAME")) &&
            contains(*events, Kind::File, src,
                     bytes.find("__builtin_FILE()")) &&
            contains(
                *events, Kind::FileName, src,
                bytes.find("__builtin_FILE_NAME()", bytes.find("#line"))) &&
            contains(*events, Kind::File, src,
                     bytes.find("__builtin_FILE()",
                                bytes.find("_Static_assert(sizeof"))) &&
            contains(*events, Kind::FileName, hdr,
                     header.find("__builtin_FILE_NAME")) &&
            contains(*events, Kind::File, src,
                     bytes.find("__builtin_FILE()", bytes.find("typedef"))) &&
            contains(
                *events, Kind::FileName, src,
                bytes.find("__builtin_FILE_NAME()", bytes.find("default:"))),
        "direct, alias, header, type bound and unevaluated Generic are "
        "observed");
    bool pasted = false, wrapped = false;
    for (const auto &event : *events) {
      if (event.kind == Kind::FileName &&
          at(event.invocation.expansion, src, bytes.find("JOIN(__builtin_")))
        pasted = !event.invocation.spelling;
      if (event.kind == Kind::File &&
          at(event.invocation.expansion, hdr, header.rfind("HEADER_FILE()")))
        wrapped =
            at(event.invocation.spelling, hdr, header.find("__builtin_FILE()"));
    }
    require(pasted && wrapped,
            "physical macro spelling/expansion, unknown pasted spelling");
  }
  const auto folded = bytes.find("__builtin_FILE()", bytes.find("constructor"));
  require(
      contains(evidence.tokenCandidates, Kind::File, src, folded) &&
          !contains(evidence.astExpressions, Kind::File, src, folded),
      "constructor attribute erases the expression but not its token evidence");

  const auto excluded = assessClosedReplay(replay);
  require(excluded.state() == State::Excluded &&
              countFindings(excluded.exclusions,
                            Exclusion::SourceLocationExpression) ==
                  evidence.astExpressions.size() &&
              countFindings(excluded.proofGaps,
                            Gap::SourceLocationTokenCandidate) ==
                  evidence.tokenCandidates.size(),
          "tokens and Sema expressions give independent findings without "
          "matching them");

  for (const auto suffix :
       {StringRef("#error stopped\n"),
        StringRef("const char *bad = __builtin_FILE(1);\n")}) {
    const auto broken = bytes + suffix.str();
    const auto invalid = profile(broken, header);
    const auto failed = traceProfile(invalid, replay);
    require(failed == traceProfile(invalid) &&
                replay.run == ReplayRun::EndedWithError &&
                evidence.tokenWatcherInstalled &&
                evidence.astWalk == Walk::NotRun &&
                evidence.astExpressions.empty() &&
                contains(evidence.tokenCandidates, Kind::File, src, folded),
            "failed frontends retain token prefix without claiming a retained "
            "AST walk");
    if (!suffix.starts_with("#"))
      require(contains(evidence.tokenCandidates, Kind::File, src,
                       bytes.size() + suffix.find("__builtin_FILE")),
              "a malformed call may have a keyword candidate without a Sema "
              "expression");
  }
  auto empty = profile("");
  checkClean(traceProfile(empty, replay), replay);
  require(evidence.tokenWatcherInstalled &&
              evidence.astWalk == Walk::VisitedRetainedAst &&
              evidence.tokenCandidates.empty() &&
              evidence.astExpressions.empty(),
          "empty observations still distinguish an executed collector");
  empty.target = "unknown-unknown-unknown";
  traceProfile(empty, replay);
  require(replay.run == ReplayRun::NotRun && !evidence.tokenWatcherInstalled &&
              evidence.astWalk == Walk::NotRun,
          "target initialization failure leaves both collectors unstarted");
}

void negativeQualification() {
  // #38: a real clean session with an ordinary false probe, a line alias,
  // and inactive next/FILE text is neither excluded nor proved eligible.
  const auto ordinary = profile(R"c(#if __has_include("absent.h")
#error unexpected file
#endif
#if 0
#include_next "/ignored.h"
const char *ignored = __FILE__;
#endif
#line 23 "a/display/name.c"
int f(void) { return 0; }
)c");
  ProfileReplayEvidence evidence;
  checkClean(traceProfile(ordinary, evidence), evidence);
  require(evidence.lookups.size() == 1 && !evidence.lookups[0].resolvedPath,
          "the ordinary probe actually ran and was false");
  const auto normal = assessClosedReplay(evidence);
  require(normal.state() == State::Unproven && normal.exclusions.empty() &&
              normal.proofGaps.size() == 1 &&
              normal.proofGaps[0].reason == Gap::CapabilityAuditMissing,
          "ordinary false and a display alias do not add spurious reasons");
  checkClean(traceProfile(profile(""), evidence), evidence);
  const auto empty = assessClosedReplay(evidence);
  require(empty.state() == State::Unproven && empty.proofGaps.size() == 1 &&
              empty.proofGaps[0].reason == Gap::CapabilityAuditMissing,
          "even a successful empty observation does not prove eligibility");

  // The real normalized-attribute form supplies a token candidate alone.
  const auto folded = profile(R"c(static void f(void)
    __attribute__((constructor(128 + sizeof(__builtin_FILE()))));
static void f(void) {}
)c");
  checkClean(traceProfile(folded, evidence), evidence);
  const auto candidate = assessClosedReplay(evidence);
  require(candidate.state() == State::Unproven &&
              candidate.exclusions.empty() &&
              countFindings(candidate.proofGaps,
                            Gap::SourceLocationTokenCandidate) == 1,
          "a token candidate without a retained expression is unproven, not "
          "excluded");

  // Pure contrasts for observation states/locations not generally inducible
  // from Clang. Default evidence must not be read as a target refusal.
  const auto unstarted = assessClosedReplay({});
  require(unstarted.exclusions.empty() &&
              countFindings(unstarted.proofGaps, Gap::FrontendNotRun) == 1 &&
              countFindings(unstarted.proofGaps,
                            Gap::SourceLocationWatcherNotInstalled) == 1 &&
              countFindings(unstarted.proofGaps, Gap::RetainedAstWalkNotRun) ==
                  1,
          "unstarted collectors and frontend give separate gaps without target "
          "inference");
  evidence.sourceLocation.astWalk = ReplaySourceLocationWalk::Interrupted;
  evidence.sourceLocation.astExpressions.push_back(
      {ReplaySourceLocationBuiltin::File, {}});
  const auto interrupted = assessClosedReplay(evidence);
  require(interrupted.state() == State::Excluded &&
              interrupted.exclusions.size() == 1 &&
              interrupted.exclusions[0].reason ==
                  Exclusion::SourceLocationExpression &&
              !interrupted.exclusions[0].location.spelling &&
              !interrupted.exclusions[0].location.expansion &&
              !interrupted.exclusions[0].directive &&
              countFindings(interrupted.proofGaps,
                            Gap::RetainedAstWalkInterrupted) == 1 &&
              countFindings(interrupted.proofGaps,
                            Gap::SourceLocationTokenCandidate) == 1,
          "confirmed evidence can coexist with unknown coordinates and an "
          "incomplete walk");

  // The classifier consumes frontend flags, not a new lexical path policy.
  for (auto flag : {&ReplayLookupPath::rooted, &ReplayLookupPath::drivePrefixed,
                    &ReplayLookupPath::uncLike, &ReplayLookupPath::backslash,
                    &ReplayLookupPath::parentComponent}) {
    ProfileReplayEvidence pathEvidence;
    ReplayLookupPath shape{};
    shape.*flag = true;
    const ReplayPhysicalPoint hash{"/project/src/main.c", 7};
    pathEvidence.lookups.push_back({ReplayLookupKind::Include,
                                    ReplayLookupForm::IncludeNext,
                                    "reported-name",
                                    false,
                                    hash,
                                    {},
                                    std::nullopt,
                                    shape});
    const auto result = assessClosedReplay(pathEvidence);
    require(result.exclusions.size() == 2 &&
                countFindings(result.exclusions,
                              Exclusion::NonportableLookup) == 1 &&
                countFindings(result.exclusions,
                              Exclusion::IncludeNextDirective) == 1 &&
                std::all_of(result.exclusions.begin(), result.exclusions.end(),
                            [](const auto &finding) {
                              return at(finding.directive,
                                        "/project/src/main.c", 7) &&
                                     !finding.location.spelling &&
                                     !finding.location.expansion;
                            }),
            "independent findings preserve the reported hash but not unknown "
            "operands");
  }
}

void effectiveReplaySettings(const std::filesystem::path &hostFixtureDir) {
  // #40: initialization evidence is independent of PP actions and #38.
  const auto makeInput = [](StringRef source, StringRef map) {
    auto input = profile(source, "#define PICK 1\n");
    input.includeRoots = {"second", "missing", "plain", "map", "inc", "second"};
    input.files.push_back({"second/h.h", "#define PICK 2\n"});
    input.files.push_back({"plain", "not a directory or map"});
    input.files.push_back({"map", map});
    return input;
  };
  // Supply a valid but empty Apple header map from memory, not from the host.
  const clang::HMapHeader header{clang::HMAP_HeaderMagicNumber,
                                 clang::HMAP_HeaderVersion,
                                 0,
                                 sizeof(clang::HMapHeader) +
                                     sizeof(clang::HMapBucket),
                                 0,
                                 1,
                                 0};
  const clang::HMapBucket bucket{};
  std::string map(reinterpret_cast<const char *>(&header), sizeof(header));
  map.append(reinterpret_cast<const char *>(&bucket), sizeof(bucket));
  map.push_back('\0');
  constexpr auto source = R"c(int f(int x) { return x ? 1 : 0; }
#include <h.h>
_Static_assert(PICK == 2, "effective angle order");
_Static_assert(__STDC_VERSION__ == 201710L, "C17");
_Static_assert(sizeof(void *) == 8 && __x86_64__, "explicit fixture target");
typedef __typeof__(0) gnu_int;
_Static_assert(sizeof(gnu_int) == 4, "GNU typeof");
#pragma once
)c";
  const auto input = makeInput(source, map);
  ProfileReplayEvidence replay;
  using Init = ReplayTargetInitialization;
  using Kind = ReplaySearchRootKind;
  require(replay.settings.target.initialization == Init::NotAttempted &&
              !replay.settings.invocation && !replay.settings.vfs &&
              !replay.settings.preprocessor && !replay.settings.externalSources,
          "fresh evidence does not claim any configured or effective settings");
  const IndexedMain main(input.mainContent.str());
  ProfileComplexity complexity, ordinary;
  const auto trace = traceProfile(input, main, complexity, replay);
  checkClean(trace, replay);
  require(
      trace == traceProfile(input, main, ordinary) &&
          complexity.source.at(0).source.value ==
              ordinary.source.at(0).source.value &&
          complexity.source.at(0).difference.value ==
              ordinary.source.at(0).difference.value &&
          complexity.effective.at(0).evidence.exact() ==
              ordinary.effective.at(0).evidence.exact() &&
          complexity.effective.at(0).evidence.exact() == 2,
      "recording settings leaves ordinary JSON and internal S/E/D unchanged");
  const auto &settings = replay.settings;
  require(settings.target.initialization == Init::Initialized &&
              settings.target.requestedTriple == input.target &&
              settings.target.actualTriple == input.target &&
              settings.invocation && settings.vfs && settings.preprocessor &&
              settings.externalSources,
          "an explicit fixture target and all reached initialization stages "
          "are recorded");
  const auto &inv = *settings.invocation;
  require(inv.requestedLanguage == ReplayInvocationSettings::Language::GnuC17 &&
              !inv.builtinHeaders && !inv.systemHeaders &&
              !inv.cxxSystemHeaders && inv.predefines && !inv.forcedIncludes &&
              !inv.remaps && !inv.pchOrPreamble && !inv.explicitModuleInputs &&
              !inv.prebuiltImplicitModules && !inv.implicitModuleMaps &&
              !inv.moduleCachePathConfigured && !inv.vfsOverlays &&
              settings.vfs->binding == ReplayVfsBinding::SnapshotInMemory &&
              settings.vfs->workingDirectory == input.nativePath("."),
          "configured options and actual memory binding, not inferred from "
          "callback silence");
  const auto &pp = *settings.preprocessor;
  require(pp.gnu17Standard && pp.c17 && pp.gnuMode && !pp.cxx && !pp.objc &&
              !pp.modules && !pp.cxxModules && pp.implicitModules &&
              !pp.moduleApiNotes && !settings.externalSources->ast &&
              !settings.externalSources->sema &&
              !settings.externalSources->preprocessor,
          "effective PP flags and external sources at initialization only");
  std::vector<std::string> requested;
  for (auto root : input.includeRoots)
    requested.push_back(input.nativePath(root));

  require(inv.requestedRoots == requested && pp.roots.size() == 3 &&
              pp.roots[0].path == input.nativePath("second") &&
              pp.roots[0].kind == Kind::Directory && !pp.roots[1].path &&
              pp.roots[1].kind == Kind::HeaderMap &&
              pp.roots[2].path == input.nativePath("inc") &&
              pp.roots[2].kind == Kind::Directory,
          "realized order omits missing, non-map file and duplicate roots but "
          "retains a valid map");
  const auto decision = assessClosedReplay(replay);
  require(
      replay.pragmaStarts.size() == 1 && !pp.modules &&
          countFindings(decision.proofGaps, Gap::PragmaHandlerUnproven) == 1 &&
          countFindings(decision.proofGaps, Gap::CapabilityAuditMissing) == 1,
      "pragma beginnings remain independent of module settings and capability "
      "audit");

  auto invalid = input;
  invalid.target = "unknown-unknown-unknown";
  const auto failure = traceProfile(invalid, replay);
  require(failure == traceProfile(invalid) && replay.run == ReplayRun::NotRun &&
              settings.target.initialization == Init::ClangUnknownTriple &&
              settings.target.requestedTriple == invalid.target &&
              !settings.target.actualTriple && settings.invocation &&
              !settings.vfs && !settings.preprocessor &&
              !settings.externalSources,
          "typed Clang rejection retains invocation but not stale success "
          "evidence");
  invalid.target.clear();
  traceProfile(invalid, replay);
  require(settings.target.requestedTriple.empty() &&
              !settings.target.actualTriple &&
              settings.target.initialization != Init::Initialized &&
              !settings.preprocessor,
          "missing explicit target does not fall back to the host");

  // Name a real host file directly: a relative probe would only test the
  // virtual search roots and never present this candidate to HeaderSearch.
  const auto hostFile = std::filesystem::canonical(hostFixtureDir / "header.h");
  require(hostFile.is_absolute() && std::filesystem::is_regular_file(hostFile),
          "the exact absolute host candidate must exist");
  const auto hostName = hostFile.generic_u8string();
  require(hostName.find_first_of("\"\\\r\n") == std::string::npos,
          "host fixture path must be representable as a quoted header name");
  const std::string hostSource =
      "#if __has_include(\"" + hostName +
      "\")\n#error host file escaped the VFS\n#endif\n";
  const auto hostProbe = profile(hostSource);
  const auto hostTrace = traceProfile(hostProbe, replay);
  checkClean(hostTrace, replay);
  require(settings.vfs &&
              settings.vfs->binding == ReplayVfsBinding::SnapshotInMemory &&
              replay.lookups.size() == 1 &&
              replay.lookups[0].kind == ReplayLookupKind::HasInclude &&
              replay.lookups[0].lookupName == hostName &&
              (replay.lookups[0].path.rooted ||
               replay.lookups[0].path.drivePrefixed) &&
              !replay.lookups[0].resolvedPath &&
              hostTrace == traceProfile(hostProbe),
          "Clang probed the exact existing host path and got false in the "
          "memory VFS");

  // Keep the separate relative lookup as the VFS registration contrast.
  auto probe = profile(R"c(#if !__has_include("header.h")
#error expected a snapshot header
#endif
)c");
  probe.includeRoots = {".", "inc"};
  const auto missing = traceProfile(probe, replay);
  require(replay.run == ReplayRun::EndedWithError && settings.vfs &&
              replay.lookups.size() == 1 && !replay.lookups[0].resolvedPath &&
              missing == traceProfile(probe),
          "the relative header is absent before VFS registration");
  probe.files.push_back({"header.h", "/* snapshot-only contents */"});
  const auto registered = traceProfile(probe, replay);
  checkClean(registered, replay);
  require(replay.lookups.size() == 1 &&
              replay.lookups[0].resolvedPath == "/project/header.h",
          "the same probe succeeds after VFS registration");
}

void restrictedProfileRunner() {
  // #42: the narrow trial is separate from passive/ordinary trace and from
  // eligibility. Its completed state alone does not lift #38's audit gap.
  using State = RestrictedProfileState;
  const IndexedMain source(R"c(#include <h.h>
int f(int x) { return BRANCH(x); }
#if 0
#pragma clang module import inactive
_Pragma("GCC dependency \"inactive.h\"")
#endif
#include <h.h>
_Static_assert(__STDC_VERSION__ == 201710L && __x86_64__, "fixture configuration");
)c");
  const auto guarded = R"c(#ifndef GUARD_H
#define GUARD_H
#if __has_include(<h.h>)
#define BRANCH(x) ((x) ? 1 : 0)
#endif
#endif
)c";
  auto input = profile(source.bytes(), guarded);
  input.includeRoots = {"inc", "second"};
  input.files.push_back({"second/h.h", "#error roots were reordered\n"});
  const auto result = runRestrictedProfile(input, source);
  ProfileReplayEvidence ordinary;
  ProfileComplexity ordinaryComplexity;
  const auto usual = traceProfile(input, source, ordinaryComplexity, ordinary);
  checkClean(usual, ordinary);
  require(result.state == State::CompletedForEvidence &&
              result.replay.run == ReplayRun::EndedWithoutError &&
              result.replay.pragmaStarts.empty() &&
              result.replay.lookups.size() == 3 &&
              result.replay.settings.target.actualTriple == input.target &&
              result.replay.settings.preprocessor->gnu17Standard &&
              !result.replay.settings.preprocessor->pragmasEnabled &&
              !result.replay.settings.preprocessor->implicitModules &&
              ordinary.settings.preprocessor->pragmasEnabled &&
              ordinary.settings.preprocessor->implicitModules &&
              result.replay.settings.preprocessor->roots[0].path ==
                  input.nativePath("inc") &&
              result.replay.settings.preprocessor->roots[1].path ==
                  input.nativePath("second") &&
              result.complexity.source.at(0).difference.value == 1 &&
              result.complexity.source.at(0).difference.value ==
                  ordinaryComplexity.source.at(0).difference.value &&
              result.complexity.effective.at(0).evidence.exact() == 2 &&
              countFindings(assessClosedReplay(result.replay).proofGaps,
                            Gap::CapabilityAuditMissing) == 1,
          "guarded textual includes and GNU C17 complete trial without a "
          "positive qualification");

  const auto assertStops = [&](BuildProfile bad, State state) {
    const auto invalid = runRestrictedProfile(bad, source);
    require(invalid.state == state && invalid.replay.run == ReplayRun::NotRun &&
                !invalid.complexity.astObserved &&
                invalid.complexity.source.size() == 1 &&
                invalid.complexity.source[0].source.value == 1 &&
                !invalid.complexity.source[0].difference.value,
            "an invalid request stops before ParseAST and preserves source "
            "evidence");
    return invalid.replay.settings.target.initialization;
  };
  auto bad = input;
  bad.target.clear();
  require(assertStops(bad, State::InvalidTargetInput) ==
              ReplayTargetInitialization::NotAttempted,
          "empty target does not get a host default");
  bad.target = "unknown-unknown-unknown";
  require(assertStops(bad, State::TargetInitializationFailed) ==
              ReplayTargetInitialization::ClangUnknownTriple,
          "typed Clang refusal, not a product allowlist decision");
  for (const auto &[root, state] :
       {std::pair<StringRef, State>{"inc", State::DuplicateRoot},
        {"absent", State::MissingRoot},
        {"inc/h.h", State::NonDirectoryRoot},
        {"../outside", State::InvalidRootPath}}) {
    bad = input;
    bad.includeRoots.push_back(root);
    assertStops(bad, state);
  }
  bad = input;
  bad.files[0].content = "int different;";
  assertStops(bad, State::MainBytesMismatch);
  bad = input;
  bad.files.erase(bad.files.begin());
  assertStops(bad, State::InvalidSnapshot);

  const auto assertPragma = [](const BuildProfile &active,
                               const IndexedMain &indexed,
                               ReplayPragmaIntroducer kind) {
    const auto restricted = runRestrictedProfile(active, indexed);
    require(restricted.state == State::PragmaStarted &&
                restricted.replay.settings.preprocessor &&
                !restricted.replay.settings.preprocessor->pragmasEnabled &&
                restricted.replay.pragmaStarts.size() == 1 &&
                restricted.replay.pragmaStarts[0].introducer == kind &&
                !restricted.complexity.astObserved &&
                restricted.complexity.effective.empty() &&
                restricted.complexity.source.at(0).source.value == 1 &&
                !restricted.complexity.source[0].difference.value &&
                restricted.replay.sourceLocation.astWalk ==
                    ReplaySourceLocationWalk::NotRun,
            "active pragma is a trial stop, not handler identification or "
            "ordinary AST evidence");
    return restricted;
  };

  const IndexedMain onceMain(
      "int f(void) { return 0; }\n#include <h.h>\n#include <h.h>\n");
  const auto onceInput = profile(onceMain.bytes(), R"c(#if __has_include(<h.h>)
#endif
#pragma once
)c");
  checkClean(traceProfile(onceInput, ordinary), ordinary);
  // When the handler does not run, the second entry reaches the header's probe.
  const auto once = runRestrictedProfile(onceInput, onceMain);
  require(
      once.state == State::PragmaStarted &&
          once.replay.pragmaStarts.size() == 2 &&
          once.replay.lookups.size() == 4 &&
          ordinary.pragmaStarts.size() == 1 && ordinary.lookups.size() == 3 &&
          !once.complexity.astObserved && once.complexity.effective.empty() &&
          !once.complexity.source.at(0).difference.value,
      "pragma once is observed twice without its ordinary once-only effect");

  using Pragma = ReplayPragmaIntroducer;
  struct HandlerCase {
    StringRef line;
    Pragma kind;
    unsigned missingId;
    StringRef ordinaryMessage;
  };
  for (const auto &test :
       {HandlerCase{"#pragma GCC dependency \"absent.h\"\n", Pragma::HashPragma,
                    clang::diag::err_pp_file_not_found,
                    "'absent.h' file not found"},
        {"_Pragma(\"GCC dependency \\\"absent.h\\\"\")\n",
         Pragma::CPragmaOperator, clang::diag::err_pp_file_not_found,
         "'absent.h' file not found"},
        {"#pragma clang module import absent\n", Pragma::HashPragma,
         clang::diag::err_module_not_found, "module 'absent' not found"}}) {
    const IndexedMain active("int f(void) { return 0; }\n" + test.line.str());
    const auto configured = profile(active.bytes());
    const auto trace = traceProfile(configured, ordinary);
    const auto hasMessage = [&](const auto &diagnostics) {
      return diagnostics && std::any_of(diagnostics->begin(),
                                        diagnostics->end(), [&](const auto &d) {
                                          const auto *obj = d.getAsObject();
                                          return obj &&
                                                 obj->getString("message") ==
                                                     test.ordinaryMessage;
                                        });
    };
    require(
        ordinary.run == ReplayRun::EndedWithError &&
            ordinary.pragmaStarts.size() == 1 &&
            (hasMessage(trace.getArray("diagnostics")) ||
             hasMessage(trace.getObject("ast")->getArray("diagnostics"))),
        "the ordinary handler reports the specific missing dependency/module");
    const auto trial = assertPragma(configured, active, test.kind);
    // The disabled handler leaves residual tokens in 18.1.8. Check the
    // specific missing diagnostic is absent, not that parsing became clean.
    require(trial.replay.run == ReplayRun::EndedWithError &&
                !trial.trialErrorIds.empty() &&
                std::find(trial.trialErrorIds.begin(),
                          trial.trialErrorIds.end(),
                          test.missingId) == trial.trialErrorIds.end(),
            "only residual errors remain under pragma suppression");
  }

  const IndexedMain malformed("int f(void) { return 0; }\n_Pragma(1)\n");
  const auto failed =
      runRestrictedProfile(profile(malformed.bytes()), malformed);
  require(failed.state == State::FrontendError &&
              failed.replay.pragmaStarts.empty() &&
              !failed.complexity.astObserved,
          "a malformed pragma can fail before the start notification");
}

void restrictedIncludeBoundaries() {
  using Trial = RestrictedProfileState;
  using Form = ReplayLookupForm;
  const auto run = [](const IndexedMain &main, StringRef header,
                      ReplayRun expected) {
    auto input = profile(main.bytes(), header);
    ProfileReplayEvidence ordinary;
    const auto normal = traceProfile(input, ordinary);
    require(normal == traceProfile(input) && ordinary.run == expected,
            "ordinary frontend control retains the same JSON and run state");
    auto trial = runRestrictedProfile(input, main);
    require(trial.replay.run == expected && trial.replay.pragmaStarts.empty() &&
                trial.replay.lookups.size() == ordinary.lookups.size() &&
                trial.replay.probeBuiltins.size() ==
                    ordinary.probeBuiltins.size() &&
                trial.state == (expected == ReplayRun::EndedWithError
                                    ? Trial::FrontendError
                                    : Trial::CompletedForEvidence) &&
                countFindings(assessClosedReplay(trial.replay).proofGaps,
                              Gap::CapabilityAuditMissing) == 1,
            "restricted trial mirrors the ordinary include outcome, not a "
            "proof of capability");
    return trial;
  };

  const auto twice = R"c(#if __has_include(<never.h>)
#error ordinary relative probe must be false
#endif
#ifdef FIRST
#define SECOND 1
#else
#define FIRST 1
#endif
)c";
  for (bool import : {false, true}) {
    const std::string directive =
        import ? "#import <h.h>\n" : "#include <h.h>\n";
    const IndexedMain main(
        directive + directive +
        (import ? "#ifdef SECOND\n" : "#ifndef SECOND\n") +
        "#error incorrect re-entry\n#endif\nint f(void) {return 0;}\n");
    const auto trial = run(main, twice, ReplayRun::EndedWithoutError);
    const auto &observations = trial.includeEvidence;
    const auto &lookups = trial.replay.lookups;
    require(observations.importNotifications == (import ? 2u : 0u) &&
                observations.includeNextNotifications == 0 &&
                observations.hasIncludeNextExpansions == 0 &&
                lookups[0].form == (import ? Form::Unknown : Form::Include) &&
                std::count_if(lookups.begin(), lookups.end(),
                              [](const auto &row) {
                                return row.kind ==
                                           ReplayLookupKind::HasInclude &&
                                       row.form == Form::Unknown &&
                                       !row.resolvedPath;
                              }) == (import ? 1 : 2),
            "both import notifications survive the once-only effect; ordinary "
            "false is not next");
  }

  const IndexedMain guard(R"c(#include_next <h.h>
#include_next <h.h>
#if 0
#import <h.h>
#include_next <h.h>
#endif
_Static_assert(FOUND == 1, "primary next starts with normal roots");
)c");
  const StringRef guardedHeader =
      "#ifndef H_GUARD\n#define H_GUARD\n#define FOUND 1\n"
      "#if __has_include(<never.h>)\n#endif\n#endif\n";
  const auto guardedControl =
      traceProfile(profile(guard.bytes(), guardedHeader));
  const auto *events = guardedControl.getArray("events");
  require(events && std::count_if(events->begin(), events->end(),
                                  [](const auto &event) {
                                    const auto *obj = event.getAsObject();
                                    return obj && obj->getString("directive") ==
                                                      StringRef("ifndef");
                                  }) == 1,
          "ordinary Clang does not re-lex the header's outer guard");
  const auto primary = run(guard, guardedHeader, ReplayRun::EndedWithoutError);
  require(primary.includeEvidence.includeNextNotifications == 2 &&
              primary.includeEvidence.importNotifications == 0 &&
              primary.replay.lookups.size() == 3 &&
              primary.replay.lookups.back().resolvedPath == "/project/inc/h.h",
          "warning-only primary next and include-guard skip still notify");

  for (StringRef directive : {"#include_next", "#import"}) {
    const IndexedMain missing(directive.str() + " <missing.h>\n");
    const auto miss = run(missing, "", ReplayRun::EndedWithError);
    require(miss.replay.lookups.size() == 1 &&
                !miss.replay.lookups[0].resolvedPath &&
                miss.includeEvidence.includeNextNotifications ==
                    (directive == "#include_next" ? 1u : 0u) &&
                miss.includeEvidence.importNotifications ==
                    (directive == "#import" ? 1u : 0u),
            "missing header errors can still emit typed notifications");
    const IndexedMain malformed(directive.str() + " 17\n");
    const auto broken = run(malformed, "", ReplayRun::EndedWithError);
    require(
        broken.replay.lookups.empty() &&
            broken.includeEvidence.includeNextNotifications == 0 &&
            broken.includeEvidence.importNotifications == 0,
        "bad operands fail before the callback; no directive-start inference");
  }

  const IndexedMain pseudo(R"c(#line 1 "<built-in>"
#__include_macros "h.h"
)c");
  const auto forged =
      run(pseudo, "#error must not enter\n", ReplayRun::EndedWithError);
  require(forged.replay.lookups.empty() &&
              std::find(forged.trialErrorIds.begin(),
                        forged.trialErrorIds.end(),
                        clang::diag::pp_include_macros_out_of_predefines) !=
                  forged.trialErrorIds.end(),
          "a presumed built-in name does not enter the predefines-only route");
}

void restrictedFileBoundaries(const std::filesystem::path &root) {
  using Trial = RestrictedProfileState;
  using Walk = ReplaySourceLocationWalk;
  const auto run = [](const IndexedMain &main, StringRef header,
                      ReplayRun expected, std::size_t ppCount,
                      std::size_t candidates, std::size_t retained) {
    const auto input = profile(main.bytes(), header);
    ProfileReplayEvidence ordinary;
    ProfileComplexity complexity;
    const auto trace = traceProfile(input, main, complexity, ordinary);
    auto trial = runRestrictedProfile(input, main);
    const bool clean = expected == ReplayRun::EndedWithoutError;
    require(trace == traceProfile(input) && ordinary.run == expected &&
                trial.replay.run == expected &&
                trial.state == (clean ? Trial::CompletedForEvidence
                                      : Trial::FrontendError) &&
                complexity.astObserved == clean &&
                trial.complexity.astObserved == clean,
            "ordinary and restricted FILE controls finish in the same phase");
    for (const auto *replay : {&ordinary, &trial.replay}) {
      const auto &evidence = replay->sourceLocation;
      const auto qualification = assessClosedReplay(*replay);
      require(
          replay->fileBuiltins.size() == ppCount &&
              evidence.tokenWatcherInstalled &&
              evidence.astWalk ==
                  (clean ? Walk::VisitedRetainedAst : Walk::NotRun) &&
              evidence.tokenCandidates.size() == candidates &&
              evidence.astExpressions.size() == retained &&
              countFindings(qualification.exclusions,
                            Exclusion::FileMacroExpansion) == ppCount &&
              countFindings(qualification.exclusions,
                            Exclusion::SourceLocationExpression) == retained &&
              countFindings(qualification.proofGaps,
                            Gap::SourceLocationTokenCandidate) == candidates &&
              countFindings(qualification.proofGaps,
                            Gap::CapabilityAuditMissing) == 1,
          "FILE channels stay independent and never remove the audit gap");
      if (clean && !ppCount && !retained)
        require(
            qualification.state() == State::Unproven,
            "empty channels or a candidate alone are not positive or excluded");
    }
    return trial;
  };
  constexpr auto clean = ReplayRun::EndedWithoutError;
  constexpr auto error = ReplayRun::EndedWithError;
  const auto source = readFixture(root / "main.c");
  const auto header = readFixture(root / "header.h");
  const IndexedMain golden(source);
  run(golden, header, clean, 0, 25, 24);

  // Isolate the folded case rather than pairing candidates and AST nodes
  // even by coincident positions. The constructor takes an integer priority.
  const IndexedMain folded(R"c(#define FWD(x) x
static void init(void) __attribute__((constructor(128 + sizeof(FWD(__builtin_FILE())))));
static void init(void) {}
)c");
  run(folded, "", clean, 0, 1, 0);

  const IndexedMain pp(R"c(#define CAT(a,b) a ## b
#define DROP(x)
#define FORWARD(x) DROP(x)
const char *file = __FILE__;
const char *base = __BASE_FILE__;
const char *name = CAT(__FILE_,NAME__);
FORWARD(__FILE__)
FORWARD(__builtin_FILE_NAME())
)c");
  const auto macros = run(pp, "", clean, 4, 0, 0);
  for (auto kind : {ReplayFileBuiltin::File, ReplayFileBuiltin::BaseFile,
                    ReplayFileBuiltin::FileName}) {
    require(std::count_if(macros.replay.fileBuiltins.begin(),
                          macros.replay.fileBuiltins.end(),
                          [kind](const auto &row) {
                            return row.kind == kind;
                          }) == (kind == ReplayFileBuiltin::File ? 2 : 1),
            "actual FILE builtin expands even if forwarding later discards it");
  }

  const IndexedMain inert(R"c(#line 88 "/not-mounted/generated.c"
#define UNUSED __FILE__ __BASE_FILE__ __FILE_NAME__ __builtin_FILE()
#if 0
const char *a = __FILE__;
const char *b = __builtin_FILE_NAME();
#endif
#if !defined(__FILE_NAME__)
#error expected defined, not expanded
#endif
#undef __FILE__
#define __FILE__ "user definition"
const char *user = __FILE__;
const char *text = "__builtin_FILE_NAME()";
)c");
  run(inert, "", clean, 0, 0, 0);

  // The identifier at statement start makes ParseStatementOrDeclaration
  // peek at the FILE keyword when testing for a label. This malformed input
  // exercises that supply edge without asserting that all cached tokens are
  // observed or that recovery constructs a source-location expression.
  const IndexedMain peek(R"c(int f(void) {
  int x = 0;
  x __builtin_FILE();
  return x;
}
)c");
  run(peek, "", error, 0, 1, 0);

  for (const auto suffix :
       {"#error stop in PP\n", "const char *bad = __builtin_FILE(1);\n"}) {
    const IndexedMain failed(
        std::string("const char *pp = __FILE_NAME__;\n"
                    "const char *sema = __builtin_FILE_NAME();\n") +
        suffix);
    run(failed, "", error, 1, suffix[0] == '#' ? 1 : 2, 0);
  }
}

} // namespace

int main(int argc, char **argv) {
  require(
      argc == 5,
      "pass combined, pragma, next and source location fixture directories");
  fixedTime();
  lookups();
  pathShapesAndProbeOnly();
  prefixAndMalformed();
  namesAndPhysicalLocations();
  fixedTimeSelectsBothChannels(argv[1]);
  combinedChannelsStayIndependent();
  activePragmaStarts(argv[2]);
  nextHeaderEvidence(argv[3]);
  sourceLocationBuiltinEvidence(argv[4]);
  negativeQualification();
  effectiveReplaySettings(argv[4]);
  restrictedProfileRunner();
  restrictedIncludeBoundaries();
  restrictedFileBoundaries(argv[4]);
}
