#include "lcm/lcm_engine.h"

#include "function_correspondence/correspondence.h"
#include "profile/profile_analysis.h"
#include "source_index/source_index.h"

#include "clang/Basic/Version.h"
#include "llvm/ADT/StringExtras.h"
#include "llvm/Support/FormatVariadic.h"
#include "llvm/Support/JSON.h"
#include "llvm/Support/FileSystem.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/Path.h"
#include "llvm/Support/SHA256.h"

#include <algorithm>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <stdexcept>
#include <string>

namespace {

constexpr int64_t kSourceOnlyRequestVersion = 2;
constexpr int64_t kProfileRequestVersion = 6;
constexpr int64_t kResultVersion = 20;

// lcm_status.code values.
constexpr int32_t kOk = 0;
constexpr int32_t kInvalidRequest = 1;
constexpr int32_t kUnreadableFile = 2;
constexpr int32_t kInternalError = 3;

lcm_status makeStatus(int32_t code, const char *message) {
  return lcm_status{code, message};
}

// An unknown measurement never has a numeric value on the wire.
llvm::json::Object availableMeasurement(int64_t value) {
  return llvm::json::Object{{"status", "available"}, {"value", value}};
}

llvm::json::Object unknownMeasurement(const char *reason) {
  return llvm::json::Object{{"status", "unknown"}, {"reason", reason}};
}

llvm::json::Object sourceMetricValue(llvm::StringRef id, llvm::StringRef scope,
                                     int64_t value,
                                     const char *reason = nullptr) {
  return llvm::json::Object{{"metric_id", id},
                            {"scope", scope},
                            {"measurement", reason
                                                ? unknownMeasurement(reason)
                                                : availableMeasurement(value)}};
}

struct ComplexityFailureReport {
  const char *reason;
  const char *code;
  const char *message;
};

ComplexityFailureReport complexityFailure(lcm::ComplexityFailureKind kind) {
  using Kind = lcm::ComplexityFailureKind;
  switch (kind) {
  case Kind::UnprovenSyntax:
    return {"unproven_source_structure", "source_complexity_unproven_syntax",
            "Cannot prove S_COMPLEXITY for this function's source syntax"};
  case Kind::VaryingRole:
    return {"unproven_source_structure", "source_complexity_varying_role",
            "A token's structural role for S_COMPLEXITY varies across "
            "conditional arms"};
  case Kind::StateLimit:
    return {"analysis_limit_exceeded", "source_complexity_state_limit",
            "S_COMPLEXITY exceeded the source state limit"};
  case Kind::FrameLimit:
    return {"analysis_limit_exceeded", "source_complexity_frame_limit",
            "S_COMPLEXITY exceeded the source frame budget"};
  }
  throw std::logic_error("invalid source complexity failure kind");
}

// S_COMPLEXITY and the S metrics counted by the same scan. Either all are
// available or all are unknown for the same reason, with one diagnostic.
void sourceStructure(llvm::json::Object &function,
                     const lcm::BranchComplexity &metric,
                     std::vector<lcm::SourceDiagnostic> &diagnostics) {
  if (metric.value.has_value() == metric.failure.has_value())
    throw std::logic_error("invalid source complexity measurement");
  std::optional<ComplexityFailureReport> report;
  if (metric.failure) {
    report = complexityFailure(metric.failure->kind);
    diagnostics.push_back({report->code, report->message, metric.failure->range});
  }
  auto measure = [&](int64_t value) {
    return report ? unknownMeasurement(report->reason)
                  : availableMeasurement(value);
  };
  function["s_complexity"] = measure(metric.value.value_or(0));
  function["s_branch_count"] = measure(metric.branches);
  function["s_loop_count"] = measure(metric.loops);
  function["s_condition_count"] = measure(metric.conditions);
  function["nesting_depth"] = measure(metric.nesting);
  function["return_count"] = measure(metric.returns);
  function["statement_count"] = measure(metric.statements);
}

const char *unavailableName(lcm::EffectiveUnavailable reason) {
  using Reason = lcm::EffectiveUnavailable;
  switch (reason) {
  case Reason::NotApplicable:
    return "not_applicable";
  case Reason::UnmatchedFunction:
    return "unmatched_function";
  case Reason::UnresolvedEffectiveStructure:
    return "unresolved_effective_structure";
  case Reason::MissingHeader:
    return "missing_header";
  case Reason::UnsupportedCompilerFlag:
    return "unsupported_compiler_flag";
  case Reason::FrontendError:
    return "frontend_error";
  }
  throw std::logic_error("invalid E unavailability");
}

const char *diagnosticName(lcm::ProfileDiagnosticCode code) {
  using Code = lcm::ProfileDiagnosticCode;
  switch (code) {
  case Code::MissingHeader:
    return "missing_header";
  case Code::UnsupportedCompilerFlag:
    return "unsupported_compiler_flag";
  case Code::FrontendError:
    return "frontend_error";
  case Code::UnresolvedOrigin:
    return "unresolved_origin";
  }
  throw std::logic_error("invalid profile diagnostic code");
}

// ADR-002: resolved macro-origin points over resolved plus unresolved ones;
// null when there are none.
llvm::json::Value macroTraceCoverage(const lcm::EffectiveCounts &counts) {
  const auto denominator = counts.macroBody + counts.unresolvedMacro;
  if (denominator == 0)
    return nullptr;
  return llvm::json::Object{{"numerator", counts.macroBody},
                            {"denominator", denominator}};
}

llvm::json::Object effective(const lcm::EffectiveValue &value) {
  if (const auto *reason = std::get_if<lcm::EffectiveUnavailable>(&value))
    return llvm::json::Object{{"status", "unavailable"},
                              {"reason", unavailableName(*reason)}};
  const auto &counts = std::get<lcm::EffectiveCounts>(value);
  return llvm::json::Object{
      {"status", "available"},
      {"total", counts.total},
      {"source", counts.source},
      {"macro_body", counts.macroBody},
      {"builtin_or_generated", counts.builtinOrGenerated},
      {"unresolved", counts.unresolved},
      {"conditional_active", counts.conditionalActive},
      {"macro_trace_coverage", macroTraceCoverage(counts)},
      {"statements", counts.statements}};
}

// All strings, none containing NUL; `absolute` also requires absolute paths.
std::optional<std::vector<std::string>> strings(const llvm::json::Array *array,
                                                bool absolute) {
  if (!array)
    return std::nullopt;
  std::vector<std::string> result;
  for (const auto &item : *array) {
    const auto text = item.getAsString();
    if (!text || text->empty() || text->contains('\0') ||
        (absolute && !llvm::sys::path::is_absolute(*text)))
      return std::nullopt;
    result.push_back(text->str());
  }
  return result;
}

std::optional<lcm::ProfileInput> profileInput(const llvm::json::Object &request,
                                              llvm::StringRef path) {
  const auto directory = request.getString("directory");
  const auto root = request.getString("root");
  auto arguments = strings(request.getArray("arguments"), false);
  auto systemIncludes = strings(request.getArray("system_include"), true);
  const auto absolute = [](std::optional<llvm::StringRef> text) {
    return text && !text->contains('\0') && llvm::sys::path::is_absolute(*text);
  };
  if (request.size() != 7 || !absolute(directory) || !absolute(root) ||
      !llvm::sys::path::is_absolute(path) || !arguments ||
      arguments->empty() || !systemIncludes)
    return std::nullopt;
  return lcm::ProfileInput{path.str(), directory->str(), std::move(*arguments),
                           std::move(*systemIncludes), root->str()};
}

// ADR-026: a function's points per macro definition.
llvm::json::Array
macroPoints(const std::vector<lcm::MacroContribution> &contributions) {
  llvm::json::Array result;
  for (const auto &c : contributions) {
    llvm::json::Object point;
    point["file"] = static_cast<int64_t>(c.file);
    point["definition"] = static_cast<int64_t>(c.definition);
    point["resolved"] = c.resolved;
    point["unresolved"] = c.unresolved;
    point["statements"] = c.statements;
    point["expressions"] = c.expressions;
    result.push_back(std::move(point));
  }
  return result;
}

// ADR-026: [definition, file, offset] per reference.
llvm::json::Array
macroReferences(const std::vector<lcm::MacroReference> &references) {
  llvm::json::Array result;
  result.reserve(references.size());
  for (const auto &reference : references) {
    llvm::json::Array triple;
    triple.reserve(3);
    triple.push_back(static_cast<int64_t>(reference.definition));
    triple.push_back(static_cast<int64_t>(reference.at.first));
    triple.push_back(static_cast<int64_t>(reference.at.second));
    result.push_back(std::move(triple));
  }
  return result;
}

// ADR-029: [definition, file, offset, produced, written, depth] per
// expansion at a source call position.
llvm::json::Array
macroExpansions(const std::vector<lcm::MacroExpansion> &expansions) {
  llvm::json::Array result;
  result.reserve(expansions.size());
  for (const auto &expansion : expansions) {
    llvm::json::Array row;
    row.reserve(6);
    row.push_back(static_cast<int64_t>(expansion.definition));
    row.push_back(static_cast<int64_t>(expansion.at.first));
    row.push_back(static_cast<int64_t>(expansion.at.second));
    row.push_back(static_cast<int64_t>(expansion.produced));
    row.push_back(static_cast<int64_t>(expansion.written));
    row.push_back(static_cast<int64_t>(expansion.depth));
    result.push_back(std::move(row));
  }
  return result;
}

// The E of one analyzed file's functions, as fields of its record.
template <typename Position, typename Range>
void effectRecord(llvm::json::Object &record, const lcm::FileEffects &effects,
                  const Position &position, const Range &range) {
  llvm::json::Array functions;
  for (const auto &function : effects.source)
    functions.push_back(llvm::json::Object{
        {"name", function.name ? llvm::json::Value(*function.name)
                               : llvm::json::Value(nullptr)},
        {"effective", effective(function.value)},
        {"macro_points", macroPoints(function.macros)}});
  llvm::json::Array effectiveOnly;
  for (const auto &function : effects.effectiveOnly) {
    llvm::json::Value braces = nullptr;
    if (const auto &b = function.braces)
      braces = llvm::json::Object{{"open", position(b->open)},
                                  {"close", position(b->close)}};
    effectiveOnly.push_back(
        llvm::json::Object{{"name", function.name},
                           {"source_range", range(function.range)},
                           {"braces", std::move(braces)},
                           {"effective", effective(function.value)},
                           {"macro_points", macroPoints(function.macros)}});
  }
  llvm::json::Value macros = nullptr;
  if (effects.macros) {
    llvm::json::Array skipped;
    for (const auto definition : effects.macros->skipped)
      skipped.push_back(static_cast<int64_t>(definition));
    llvm::json::Object uses;
    uses["skipped"] = std::move(skipped);
    uses["references"] = macroReferences(effects.macros->references);
    uses["unresolved_expansions"] =
        macroReferences(effects.macros->unresolvedExpansions);
    uses["expansions"] = macroExpansions(effects.macros->expansions);
    macros = std::move(uses);
  }
  record["macros"] = std::move(macros);
  record["functions"] = std::move(functions);
  record["effective_only"] = std::move(effectiveOnly);
  record["unresolved_expansion_count"] =
      effects.unresolvedExpansions
          ? llvm::json::Value(*effects.unresolvedExpansions)
          : llvm::json::Value(nullptr);
  llvm::json::Value selectedArms = nullptr;
  if (effects.selectedArms) {
    llvm::json::Array arms;
    for (const auto arm : *effects.selectedArms)
      arms.push_back(static_cast<int64_t>(arm));
    selectedArms = std::move(arms);
  }
  record["selected_arms"] = std::move(selectedArms);
  llvm::json::Value undefinedMacros = nullptr;
  if (effects.undefinedMacros) {
    llvm::json::Array names;
    for (const auto &name : *effects.undefinedMacros)
      names.push_back(name);
    undefinedMacros = std::move(names);
  }
  record["undefined_macros"] = std::move(undefinedMacros);
}

template <typename Position, typename Range>
llvm::json::Object profileRecord(const lcm::ProfileAnalysis &analysis,
                                 const Position &position, const Range &range) {
  llvm::json::Array diagnostics;
  for (const auto &diagnostic : analysis.diagnostics) {
    llvm::json::Object record{{"code", diagnosticName(diagnostic.code)},
                              {"severity",
                               diagnostic.error ? "error" : "warning"},
                              {"message", diagnostic.message}};
    if (diagnostic.path)
      record["path"] = *diagnostic.path;
    if (diagnostic.position) {
      record["line"] = static_cast<int64_t>(diagnostic.position->first);
      record["column"] = static_cast<int64_t>(diagnostic.position->second);
    }
    diagnostics.push_back(std::move(record));
  }
  llvm::json::Array dependencies;
  for (const auto &dependency : analysis.dependencies)
    dependencies.push_back(llvm::json::Object{
        {"path", dependency.path}, {"sha256", "sha256:" + dependency.sha256}});
  llvm::json::Array headers;
  for (const auto &header : analysis.headers) {
    llvm::json::Object record{{"path", header.path},
                              {"sha256", "sha256:" + header.sha256}};
    effectRecord(record, header.effects, position, range);
    headers.push_back(std::move(record));
  }
  llvm::json::Object record{
      {"status", analysis.complete() ? "complete" : "partial"},
      {"diagnostics", std::move(diagnostics)},
      {"dependencies", std::move(dependencies)},
      {"headers", std::move(headers)}};
  effectRecord(record, analysis, position, range);
  return record;
}

lcm_status analyze(const char *requestJson, char **resultJson) {
  if (requestJson == nullptr || resultJson == nullptr)
    return makeStatus(kInvalidRequest, "null argument");
  *resultJson = nullptr;

  llvm::Expected<llvm::json::Value> parsed = llvm::json::parse(requestJson);
  if (!parsed) {
    llvm::consumeError(parsed.takeError());
    return makeStatus(kInvalidRequest, "request is not valid JSON");
  }
  const llvm::json::Object *request = parsed->getAsObject();
  if (request == nullptr)
    return makeStatus(kInvalidRequest, "request must be a JSON object");
  const auto version = request->getInteger("request_version");
  const auto mode = request->getString("mode");
  const auto path = request->getString("path");
  if (!path || path->empty() || path->contains('\0'))
    return makeStatus(kInvalidRequest, "path must be a non-empty string");
  std::optional<lcm::ProfileInput> profileRequest;
  if (version == kProfileRequestVersion &&
      mode == llvm::StringRef("profile")) {
    profileRequest = profileInput(*request, *path);
    if (!profileRequest)
      return makeStatus(kInvalidRequest, "invalid profile request");
    if (!llvm::sys::fs::is_directory(profileRequest->directory))
      return makeStatus(kInvalidRequest,
                        "compile directory is not a directory");
  } else if (version != kSourceOnlyRequestVersion ||
             mode != llvm::StringRef("source_only") || request->size() != 3) {
    return makeStatus(kInvalidRequest, "unsupported request version or shape");
  }
  // Read the main file once; S/P and the profile's E use these bytes.
  auto file = llvm::MemoryBuffer::getFile(*path, /*IsText=*/false,
                                          /*RequiresNullTerminator=*/false);
  if (!file)
    return makeStatus(kUnreadableFile, "cannot read the source file");
  const llvm::StringRef text = (*file)->getBuffer();

  auto digest = llvm::SHA256::hash(llvm::arrayRefFromStringRef(text));
  std::optional<lcm::IndexedMain> indexed;
  if (profileRequest)
    indexed.emplace(text.str());
  auto source = indexed ? indexed->index() : lcm::indexSource(text);
  const auto &lines = source.lines;

  llvm::json::Array values;
  values.push_back(sourceMetricValue("LOC", "S", lines.loc));
  values.push_back(sourceMetricValue("BLOC", "S", lines.bloc));
  values.push_back(sourceMetricValue("CLOC", "S", lines.cloc));
  values.push_back(sourceMetricValue("SLOC", "S", lines.sloc));

  const auto &pp = source.pp;
  values.push_back(sourceMetricValue("PP_BRANCH_COUNT", "P", pp.branches));
  values.push_back(sourceMetricValue("PP_ELIF_COUNT", "P", pp.elifs));
  values.push_back(
      sourceMetricValue("PP_DEPTH", "P", pp.depth, pp.depthReason));
  values.push_back(sourceMetricValue("P_COMPLEXITY", "P", pp.complexity,
                                     pp.complexityReason));
  // Lexical counts of the same directive scan; names in unscannable
  // directives make the dependency set unknown like P_COMPLEXITY.
  values.push_back(sourceMetricValue("PP_DEPENDENCY_COUNT", "P",
                                     pp.dependencies, pp.complexityReason));
  values.push_back(
      sourceMetricValue("M_DEFINITION_COUNT", "M", pp.definitions));

  auto position = [](lcm::Position p) {
    return llvm::json::Array{static_cast<int64_t>(p[0]),
                             static_cast<int64_t>(p[1])};
  };
  auto range = [&](const lcm::SourceRange &r) {
    return llvm::json::Object{{"start", position(r.start)},
                              {"end", position(r.end)}};
  };
  // ADR-026: every #define with a name, in source order.
  llvm::json::Array macros;
  for (const auto &macro : source.macros) {
    llvm::json::Value parameters = nullptr;
    if (macro.functionLike)
      parameters = macro.parameters
                       ? availableMeasurement(*macro.parameters)
                       : unknownMeasurement("unproven_source_structure");
    macros.push_back(
        llvm::json::Object{{"name", macro.name},
                           {"name_position", position(macro.namePosition)},
                           {"source_range", range(macro.range)},
                           {"function_like", macro.functionLike},
                           {"parameter_count", std::move(parameters)}});
  }
  llvm::json::Array functions;
  for (const auto &function : source.functions) {
    llvm::json::Array path;
    for (auto arm : function.conditionPath)
      path.push_back(position(arm));
    llvm::json::Object record{{"name", function.name},
                              {"signature", function.signature},
                              {"condition_path", std::move(path)},
                              {"source_range", range(function.range)},
                              {"parameter_count", function.parameters}};
    sourceStructure(record, function.complexity, source.diagnostics);
    // Same directive scan as the file's P metrics, over the function's range.
    auto preprocessor = [&](int64_t value, const char *reason) {
      return reason ? unknownMeasurement(reason) : availableMeasurement(value);
    };
    const auto &fp = function.pp;
    record["pp_branch_count"] = preprocessor(fp.branches, nullptr);
    record["pp_elif_count"] = preprocessor(fp.elifs, nullptr);
    record["pp_depth"] = preprocessor(fp.depth, fp.depthReason);
    record["p_complexity"] = preprocessor(fp.complexity, fp.complexityReason);
    // ADR-027: the arms that start in the function's range.
    record["conditional_arms"] =
        llvm::json::Array{static_cast<int64_t>(function.armsBegin),
                          static_cast<int64_t>(function.armsEnd)};
    functions.push_back(std::move(record));
  }
  // These are common source-only diagnostics, independent of a profile's
  // PP and AST status. Keep the existing source order (including ties).
  std::stable_sort(source.diagnostics.begin(), source.diagnostics.end(),
                   [](const auto &a, const auto &b) {
                     return a.range.start < b.range.start;
                   });
  llvm::json::Array diagnostics;
  for (const auto &diagnostic : source.diagnostics)
    diagnostics.push_back(
        llvm::json::Object{{"code", diagnostic.code},
                           {"message", diagnostic.message},
                           {"source_range", range(diagnostic.range)}});

  llvm::json::Object result;
  result["result_version"] = kResultVersion;
  result["clang_version"] = CLANG_VERSION_STRING;
  result["input_hash"] = "sha256:" + llvm::toHex(digest, /*LowerCase=*/true);
  result["values"] = std::move(values);
  result["directive_count"] = pp.directives;
  // FUNCTION_COUNT: unknown when the scan could not establish the file's
  // function set, so the file's function aggregates are not claimed (ADR-019).
  switch (source.boundaries) {
  case lcm::BoundaryLoss::None:
    result["function_count"] = availableMeasurement(
        static_cast<int64_t>(source.functions.size()));
    break;
  case lcm::BoundaryLoss::StateLimit:
    result["function_count"] = unknownMeasurement("analysis_limit_exceeded");
    break;
  case lcm::BoundaryLoss::Ambiguous:
    result["function_count"] = unknownMeasurement("ambiguous_source_range");
    break;
  case lcm::BoundaryLoss::Unsupported:
    result["function_count"] =
        unknownMeasurement("unproven_source_structure");
    break;
  }
  result["functions"] = std::move(functions);
  result["macros"] = std::move(macros);
  result["diagnostics"] = std::move(diagnostics);
  result["profile"] = profileRequest
                          ? llvm::json::Value(profileRecord(
                                lcm::analyzeProfile(*profileRequest, *indexed),
                                position, range))
                          : llvm::json::Value(nullptr);

  std::string serialized =
      llvm::formatv("{0}", llvm::json::Value(std::move(result))).str();
  char *copy = static_cast<char *>(std::malloc(serialized.size() + 1));
  if (copy == nullptr)
    return makeStatus(kInternalError, "out of memory");
  std::memcpy(copy, serialized.c_str(), serialized.size() + 1);
  *resultJson = copy;
  return makeStatus(kOk, "ok");
}

} // namespace

extern "C" {

uint32_t lcm_abi_version(void) { return LCM_ABI_VERSION; }

lcm_status lcm_analyze_file(const char *request_json, char **result_json) {
  // C++ exceptions must not cross the ABI boundary.
  try {
    return analyze(request_json, result_json);
  } catch (const std::exception &) {
    return makeStatus(kInternalError, "internal error");
  } catch (...) {
    return makeStatus(kInternalError, "internal error");
  }
}

void lcm_free_string(char *value) { std::free(value); }

} // extern "C"
