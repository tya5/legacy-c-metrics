#include "lcm/lcm_engine.h"

#include "preprocessor/profile_trace.h"
#include "source_index/source_index.h"

#include "clang/Basic/Version.h"
#include "llvm/ADT/StringExtras.h"
#include "llvm/Support/FormatVariadic.h"
#include "llvm/Support/JSON.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/SHA256.h"

#include <algorithm>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <stdexcept>
#include <string>

namespace {

constexpr int64_t kRequestVersion = 2;
constexpr int64_t kResultVersion = 6;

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

llvm::json::Object
sourceComplexity(const lcm::BranchComplexity &metric,
                 std::vector<lcm::SourceDiagnostic> &diagnostics) {
  if (metric.value.has_value() == metric.failure.has_value())
    throw std::logic_error("invalid source complexity measurement");
  if (metric.value)
    return availableMeasurement(*metric.value);
  const auto report = complexityFailure(metric.failure->kind);
  diagnostics.push_back({report.code, report.message, metric.failure->range});
  return unknownMeasurement(report.reason);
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
  if (request->getInteger("request_version") != kRequestVersion)
    return makeStatus(kInvalidRequest, "unsupported request_version");
  const auto mode = request->getString("mode");
  const auto path = request->getString("path");
  if (!path || path->empty() || path->contains('\0'))
    return makeStatus(kInvalidRequest, "path must be a non-empty string");

  std::unique_ptr<llvm::MemoryBuffer> disk;
  std::optional<lcm::BuildProfile> profile;
  llvm::StringRef text;
  if (mode == llvm::StringRef("source_only") && request->size() == 3) {
    // Source-only retains the real-file path and reads the bytes once.
    auto file = llvm::MemoryBuffer::getFile(*path, /*IsText=*/false,
                                            /*RequiresNullTerminator=*/false);
    if (!file)
      return makeStatus(kUnreadableFile, "cannot read the source file");
    disk = std::move(*file);
    text = disk->getBuffer();
  } else if (mode == llvm::StringRef("profile_trace") && request->size() == 4) {
    const auto *data = request->getObject("profile");
    if (!data || !(profile = lcm::BuildProfile::parse(*data, *path)))
      return makeStatus(kInvalidRequest,
                        "invalid profile or missing virtual main file");
    text = profile->mainContent;
  } else {
    return makeStatus(kInvalidRequest, "unsupported request shape or mode");
  }

  auto digest = llvm::SHA256::hash(llvm::arrayRefFromStringRef(text));
  auto source = lcm::indexSource(text);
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

  auto position = [](lcm::Position p) {
    return llvm::json::Array{static_cast<int64_t>(p[0]),
                             static_cast<int64_t>(p[1])};
  };
  auto range = [&](const lcm::SourceRange &r) {
    return llvm::json::Object{{"start", position(r.start)},
                              {"end", position(r.end)}};
  };
  llvm::json::Array functions;
  for (const auto &function : source.functions) {
    llvm::json::Array path;
    for (auto arm : function.conditionPath)
      path.push_back(position(arm));
    functions.push_back(llvm::json::Object{
        {"name", function.name},
        {"signature", function.signature},
        {"condition_path", std::move(path)},
        {"source_range", range(function.range)},
        {"s_complexity",
         sourceComplexity(function.complexity, source.diagnostics)}});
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
  result["functions"] = std::move(functions);
  result["diagnostics"] = std::move(diagnostics);
  result["profile"] = profile ? llvm::json::Value(lcm::traceProfile(*profile))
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
