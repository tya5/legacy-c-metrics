#include "ffi/profile_replay_wire.h"

#include "function_correspondence/complexity.h"
#include "preprocessor/profile_trace.h"
#include "preprocessor/replay_qualification.h"

#include "llvm/ADT/StringExtras.h"
#include "llvm/ADT/StringSet.h"

namespace lcm {
namespace {
using llvm::StringRef;
using namespace llvm::json;

// LLVM's DOM loses duplicates and normalizes malformed UTF-16 escapes. Walk
// the original spelling for v4 only. This grammar needs no primitive except
// strings and the literal version; the typed DOM check owns object shapes.
class ReplaySpelling {
public:
  explicit ReplaySpelling(StringRef raw) : rest(raw) {}
  bool valid() {
    space();
    if (!object(0))
      return false;
    space();
    return rest.empty();
  }

private:
  static constexpr StringRef whitespace = " \t\r\n";
  StringRef rest;
  void space() { rest = rest.ltrim(whitespace); }

  bool unit(uint16_t &value) {
    const auto hex = rest.take_front(4);
    if (hex.size() != 4 || !llvm::all_of(hex, llvm::isHexDigit) ||
        hex.getAsInteger(16, value))
      return false;
    rest = rest.drop_front(4);
    return true;
  }

  bool string() {
    if (!rest.consume_front("\""))
      return false;
    while (!rest.empty()) {
      const auto n = rest.find_first_of("\"\\");
      if (n == StringRef::npos ||
          llvm::any_of(rest.take_front(n),
                       [](unsigned char c) { return c < 0x20; }))
        return false;
      rest = rest.drop_front(n);
      if (rest.consume_front("\""))
        return true;
      rest = rest.drop_front();
      if (rest.empty())
        return false;
      if (!rest.consume_front("u")) {
        if (!StringRef("\"\\/bfnrt").contains(rest.front()))
          return false;
        rest = rest.drop_front();
        continue;
      }
      uint16_t high;
      if (!unit(high) || high == 0 || (high >= 0xDC00 && high <= 0xDFFF))
        return false;
      if (high >= 0xD800 && high <= 0xDBFF) {
        uint16_t low;
        if (!rest.consume_front("\\u") || !unit(low) || low < 0xDC00 ||
            low > 0xDFFF)
          return false;
      }
    }
    return false;
  }

  bool object(unsigned depth) {
    if (!rest.consume_front("{"))
      return false;
    space();
    if (rest.consume_front("}"))
      return true;
    llvm::StringSet<> names;
    do {
      space();
      const auto start = rest;
      if (!string())
        return false;
      auto key = parse(start.take_front(start.size() - rest.size()));
      if (!key) {
        llvm::consumeError(key.takeError());
        return false;
      }
      const auto name = key->getAsString();
      if (!name || !names.insert(*name).second)
        return false;
      space();
      if (!rest.consume_front(":"))
        return false;
      space();
      if (!(depth == 0 && *name == "request_version" ? rest.consume_front("4")
                                                     : value(depth + 1)))
        return false;
      space();
    } while (rest.consume_front(","));
    return rest.consume_front("}");
  }

  bool value(unsigned depth) {
    // top object / profile / array / entry / entry strings
    if (depth > 4 || rest.empty())
      return false;
    if (rest.starts_with("{"))
      return object(depth);
    if (!rest.consume_front("["))
      return string();
    space();
    if (rest.consume_front("]"))
      return true;
    do {
      space();
      if (!value(depth + 1))
        return false;
      space();
    } while (rest.consume_front(","));
    return rest.consume_front("]");
  }
};

const char *tag(Gate gate) {
  switch (gate) {
  case Gate::NotEvaluated:
    return "not_evaluated";
  case Gate::Failed:
    return "failed";
  case Gate::Passed:
    return "passed";
  }
  llvm_unreachable("invalid gate");
}

const char *tag(ReplayRun run) {
  switch (run) {
  case ReplayRun::NotRun:
    return "not_run";
  case ReplayRun::EndedWithoutError:
    return "ended_without_error";
  case ReplayRun::EndedWithError:
    return "ended_with_error";
  }
  llvm_unreachable("invalid replay run");
}

const char *tag(ReplayTargetInitialization target) {
  switch (target) {
  case ReplayTargetInitialization::NotAttempted:
    return "not_attempted";
  case ReplayTargetInitialization::Initialized:
    return "initialized";
  case ReplayTargetInitialization::ClangUnknownTriple:
    return "clang_unknown_triple";
  case ReplayTargetInitialization::FailedUnclassified:
    return "failed_unclassified";
  }
  llvm_unreachable("invalid target initialization");
}

const char *tag(ReplaySearchRootKind kind) {
  switch (kind) {
  case ReplaySearchRootKind::Directory:
    return "directory";
  case ReplaySearchRootKind::HeaderMap:
    return "header_map";
  case ReplaySearchRootKind::Framework:
    return "framework";
  case ReplaySearchRootKind::Unknown:
    return "unknown";
  }
  llvm_unreachable("invalid search root kind");
}

const char *tag(ReplayExclusion reason) {
  switch (reason) {
  case ReplayExclusion::FrontendError:
    return "frontend_error";
  case ReplayExclusion::NonportableLookup:
    return "nonportable_lookup";
  case ReplayExclusion::FileMacroExpansion:
    return "file_macro_expansion";
  case ReplayExclusion::SourceLocationExpression:
    return "source_location_expression";
  case ReplayExclusion::IncludeNextDirective:
    return "include_next_directive";
  case ReplayExclusion::HasIncludeNextExpansion:
    return "has_include_next_expansion";
  }
  llvm_unreachable("invalid exclusion");
}

const char *tag(ReplayProofGap reason) {
  switch (reason) {
  case ReplayProofGap::CapabilityAuditMissing:
    return "capability_audit_missing";
  case ReplayProofGap::FrontendNotRun:
    return "frontend_not_run";
  case ReplayProofGap::SourceLocationWatcherNotInstalled:
    return "source_location_watcher_not_installed";
  case ReplayProofGap::RetainedAstWalkNotRun:
    return "retained_ast_walk_not_run";
  case ReplayProofGap::RetainedAstWalkInterrupted:
    return "retained_ast_walk_interrupted";
  case ReplayProofGap::PragmaHandlerUnproven:
    return "pragma_handler_unproven";
  case ReplayProofGap::SourceLocationTokenCandidate:
    return "source_location_token_candidate";
  }
  llvm_unreachable("invalid proof gap");
}

template <class T> Value nullable(const std::optional<T> &value) {
  return value ? Value(*value) : Value(nullptr);
}

template <class Reason>
Array reasons(const std::vector<ReplayFinding<Reason>> &findings) {
  // Transfer distinct reasons, not PP/AST trace events or invented locations.
  llvm::StringSet<> seen;
  Array result;
  for (const auto &finding : findings)
    if (const auto name = tag(finding.reason); seen.insert(name).second)
      result.push_back(name);
  return result;
}

Object describe(const ReplayEffectiveSettings &settings) {
  Array requested;
  if (settings.invocation)
    for (const auto &root : settings.invocation->requestedRoots)
      requested.push_back(root);
  Value pp(nullptr);
  if (const auto &actual = settings.preprocessor) {
    Array roots;
    for (const auto &root : actual->roots)
      roots.emplace_back(
          Object{{"path", nullable(root.path)}, {"kind", tag(root.kind)}});
    pp = Object{{"gnu_c17", actual->gnu17Standard && actual->c17 &&
                                actual->gnuMode && !actual->cxx &&
                                !actual->objc},
                {"modules", actual->modules},
                {"implicit_modules", actual->implicitModules},
                {"pragmas_enabled", actual->pragmasEnabled},
                {"roots", std::move(roots)}};
  }
  Value vfs(nullptr);
  if (const auto &binding = settings.vfs)
    vfs = Object{{"snapshot_in_memory",
                  binding->binding == ReplayVfsBinding::SnapshotInMemory},
                 {"working_directory", nullable(binding->workingDirectory)}};
  Value external(nullptr);
  if (const auto &sources = settings.externalSources)
    external = Object{{"ast", sources->ast},
                      {"sema", sources->sema},
                      {"preprocessor", sources->preprocessor}};
  return Object{
      {"target", Object{{"requested", settings.target.requestedTriple},
                        {"initialization", tag(settings.target.initialization)},
                        {"actual", nullable(settings.target.actualTriple)}}},
      {"requested_roots", std::move(requested)},
      {"vfs", std::move(vfs)},
      {"preprocessor", std::move(pp)},
      {"external_sources", std::move(external)}};
}

Object difference(const ComplexityDifference &d) {
  return Object{
      {"value", nullable(d.value)},
      {"gates",
       Object{{"ast_observed", tag(d.astObserved)},
              {"correspondence_observed", tag(d.correspondenceObserved)},
              {"unique_pair", tag(d.uniquePair)},
              {"source_exact", tag(d.sourceExact)},
              {"effective_observed", tag(d.effectiveObserved)},
              {"effective_exact", tag(d.effectiveExact)},
              {"source_formula_present", tag(d.sourceFormulaPresent)},
              {"effective_formula_present", tag(d.effectiveFormulaPresent)},
              {"same_formula", tag(d.sameFormula)}}}};
}
} // namespace

std::optional<BuildProfile> parseProfileReplay(StringRef raw,
                                               const Object &request) {
  if (request.size() != 4 ||
      request.getString("mode") != StringRef("profile_replay") || !isUTF8(raw))
    return std::nullopt;
  const auto main = request.getString("main");
  const auto *data = request.getObject("profile");
  const auto *files = data ? data->getArray("files") : nullptr;
  if (!main || !files || files->size() > 4096)
    return std::nullopt;
  // Fixed inputs are capped by decoded content bytes (including main), not
  // serialized length, number of code points, names, or host file sizes.
  size_t remaining = 32 * 1024 * 1024;
  for (const auto &row : *files) {
    const auto *file = row.getAsObject();
    const auto content = file ? file->getString("content") : std::nullopt;
    if (!content || content->size() > remaining)
      return std::nullopt;
    remaining -= content->size();
  }
  if (!ReplaySpelling(raw).valid())
    return std::nullopt;
  return BuildProfile::parse(*data, *main,
                             BuildProfile::TargetCheck::InitializeInFrontend);
}

Object profileReplayRecord(const BuildProfile &profile,
                           const IndexedMain &main) {
  ProfileReplayEvidence evidence;
  ProfileComplexity complexity;
  // The existing combined entry preserves ordinary Clang semantics. #42's
  // pragma-suppressed trial is not the producer of this record.
  traceProfile(profile, main, complexity, evidence);
  const auto qualification = assessClosedReplay(evidence);
  Array effective, pairs, differences;
  for (const auto &row : complexity.effective) {
    const auto &e = row.evidence;
    Value observed(nullptr);
    if (const auto &counts = e.observed)
      observed = Object{{"source", counts->source},
                        {"macro_body", counts->macroBody},
                        {"builtin_or_generated", counts->builtinOrGenerated},
                        {"unresolved", counts->unresolved}};
    effective.emplace_back(
        Object{{"name", row.name},
               {"observed", std::move(observed)},
               {"coverage_issue_count", static_cast<int64_t>(e.issues.size())},
               {"exact", nullable(e.exact())}});
  }
  for (size_t i = 0; i < complexity.source.size(); ++i) {
    const auto &row = complexity.source[i];
    if (row.effectiveIndex)
      pairs.emplace_back(Object{
          {"source_index", static_cast<int64_t>(i)},
          {"effective_index", static_cast<int64_t>(*row.effectiveIndex)}});
    differences.push_back(difference(row.difference));
  }
  return Object{
      {"frontend", tag(evidence.run)},
      {"settings", describe(evidence.settings)},
      {"qualification",
       Object{{"state",
               qualification.exclusions.empty() ? "unproven" : "excluded"},
              {"exclusions", reasons(qualification.exclusions)},
              {"proof_gaps", reasons(qualification.proofGaps)}}},
      {"source_formula", StringRef(BranchComplexity::formula)},
      {"effective_formula", StringRef(FunctionEvaluation::formula)},
      {"ast_observed", complexity.astObserved},
      {"correspondence_observed", complexity.correspondenceObserved},
      {"effective", std::move(effective)},
      {"pairs", std::move(pairs)},
      {"differences", std::move(differences)}};
}
} // namespace lcm
