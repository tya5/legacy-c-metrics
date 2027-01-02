#include "lcm/lcm_engine.h"

#include "function_correspondence/correspondence.h"
#include "profile/include_guard.h"
#include "profile/profile_analysis.h"
#include "source_index/source_index.h"

#include "clang/Basic/Version.h"
#include "llvm/ADT/STLExtras.h"
#include "llvm/ADT/StringExtras.h"
#include "llvm/Support/JSON.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/Support/Path.h"
#include "llvm/Support/SHA256.h"

#include <algorithm>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <optional>
#include <stdexcept>
#include <string>

namespace {

constexpr int64_t kSourceOnlyRequestVersion = 2;
constexpr int64_t kProfileRequestVersion = 7;
constexpr int64_t kResultVersion = 64;

// lcm_status.code values.
constexpr int32_t kOk = 0;
constexpr int32_t kInvalidRequest = 1;
constexpr int32_t kUnreadableFile = 2;
constexpr int32_t kInternalError = 3;

lcm_status makeStatus(int32_t code, const char *message) {
  return lcm_status{code, message};
}

// The result is written straight to its string (ADR-010), never built as a
// tree first. The members of every object are written in key order, the
// order llvm::json::Value serialization uses, so the bytes are those of a
// sorted object.
using llvm::json::OStream;

// An unknown measurement never has a numeric value on the wire.
void measurement(OStream &j, int64_t value, const char *reason = nullptr) {
  j.object([&] {
    if (reason) {
      j.attribute("reason", reason);
      j.attribute("status", "unknown");
    } else {
      j.attribute("status", "available");
      j.attribute("value", value);
    }
  });
}

void measurementAttribute(OStream &j, llvm::StringRef key, int64_t value,
                          const char *reason = nullptr) {
  j.attributeBegin(key);
  measurement(j, value, reason);
  j.attributeEnd();
}

void sourceMetricValue(OStream &j, llvm::StringRef id, llvm::StringRef scope,
                       int64_t value, const char *reason = nullptr) {
  j.object([&] {
    measurementAttribute(j, "measurement", value, reason);
    j.attribute("metric_id", id);
    j.attribute("scope", scope);
  });
}

void position(OStream &j, lcm::Position p) {
  j.array([&] {
    j.value(static_cast<int64_t>(p[0]));
    j.value(static_cast<int64_t>(p[1]));
  });
}

void positionAttribute(OStream &j, llvm::StringRef key, lcm::Position p) {
  j.attributeBegin(key);
  position(j, p);
  j.attributeEnd();
}

void rangeAttribute(OStream &j, llvm::StringRef key,
                    const lcm::SourceRange &r) {
  j.attributeObject(key, [&] {
    positionAttribute(j, "end", r.end);
    positionAttribute(j, "start", r.start);
  });
}

void braces(OStream &j, const lcm::WrittenBraces &b) {
  j.object([&] {
    positionAttribute(j, "close", b.close);
    positionAttribute(j, "open", b.open);
  });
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
std::optional<ComplexityFailureReport>
structureFailure(const lcm::BranchComplexity &metric) {
  if (metric.value.has_value() == metric.failure.has_value())
    throw std::logic_error("invalid source complexity measurement");
  if (!metric.failure)
    return std::nullopt;
  return complexityFailure(metric.failure->kind);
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
  case Reason::InclusionDependent:
    return "inclusion_dependent";
  case Reason::InternalError:
    return "internal_error";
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
  case Code::InclusionDependent:
    return "inclusion_dependent";
  case Code::InternalError:
    return "internal_error";
  case Code::IgnoredAttribute:
    return "ignored_attribute";
  }
  throw std::logic_error("invalid profile diagnostic code");
}

// ADR-002: resolved macro-origin points over resolved plus unresolved ones;
// null when there are none.
void macroTraceCoverage(OStream &j, const lcm::EffectiveCounts &counts) {
  const auto denominator = counts.macroBody + counts.unresolvedMacro;
  if (denominator == 0) {
    j.value(nullptr);
    return;
  }
  j.object([&] {
    j.attribute("denominator", denominator);
    j.attribute("numerator", counts.macroBody);
  });
}

// ADR-046: what one compiled function calls.
void callsObject(OStream &j, const lcm::FunctionCalls &calls) {
  j.object([&] {
    j.attributeArray("direct", [&] {
      for (const auto &call : calls.direct)
        j.object([&] {
          j.attribute("count", call.count);
          j.attribute("external_linkage", call.externalLinkage);
          j.attribute("name", call.name);
          j.attributeBegin("record");
          if (const auto &record = call.record)
            j.object([&] {
              j.attribute("effective_only", record->effectiveOnly);
              j.attribute("file", static_cast<int64_t>(record->file));
              j.attribute("index", static_cast<int64_t>(record->index));
            });
          else
            j.value(nullptr);
          j.attributeEnd();
        });
    });
    j.attribute("indirect", calls.indirect);
    // ADR-069.
    j.attributeArray("sites", [&] {
      for (const auto &site : calls.sites)
        j.object([&] {
          j.attribute("count", site.count);
          j.attribute("inclusion_max", site.inclusionMax);
          j.attributeBegin("macro");
          if (site.macro)
            j.value(*site.macro);
          else
            j.value(nullptr);
          j.attributeEnd();
          j.attribute("name", site.name);
          positionAttribute(j, "position", site.position);
        });
    });
  });
}

const char *accessKindName(lcm::AccessKind kind) {
  switch (kind) {
  case lcm::AccessKind::Read:
    return "read";
  case lcm::AccessKind::Write:
    return "write";
  case lcm::AccessKind::ReadWrite:
    return "read_write";
  }
  return "";
}

// ADR-071.
const char *registerRuleName(lcm::RegisterRule rule) {
  switch (rule) {
  case lcm::RegisterRule::Address:
    return "address";
  case lcm::RegisterRule::Type:
    return "type";
  case lcm::RegisterRule::Variable:
    return "variable";
  }
  return "";
}

// ADR-065.
void accessesAttribute(OStream &j,
                       const std::vector<lcm::AccessRecord> &accesses) {
  j.attributeArray("accesses", [&] {
    for (const auto &access : accesses)
      j.object([&] {
        j.attribute("count", access.count);
        j.attribute("kind", accessKindName(access.kind));
        j.attributeBegin("macro");
        if (access.macro)
          j.value(*access.macro);
        else
          j.value(nullptr);
        j.attributeEnd();
        positionAttribute(j, "position", access.position);
        j.attribute("register", access.registerMatch.has_value());
        // ADR-071.
        j.attributeBegin("register_pattern");
        if (access.registerMatch && access.registerMatch->pattern)
          j.value(*access.registerMatch->pattern);
        else
          j.value(nullptr);
        j.attributeEnd();
        j.attributeBegin("register_rule");
        if (access.registerMatch)
          j.value(registerRuleName(access.registerMatch->rule));
        else
          j.value(nullptr);
        j.attributeEnd();
        j.attribute("volatile", access.isVolatile);
      });
  });
}

void effectiveAttribute(OStream &j, const lcm::EffectiveValue &value) {
  j.attributeObject("effective", [&] {
    if (const auto *reason = std::get_if<lcm::EffectiveUnavailable>(&value)) {
      j.attribute("reason", unavailableName(*reason));
      j.attribute("status", "unavailable");
      return;
    }
    const auto &counts = std::get<lcm::EffectiveCounts>(value);
    accessesAttribute(j, counts.accesses);
    j.attribute("bitwise_expression_count", counts.bitwise);
    j.attribute("builtin_or_generated", counts.builtinOrGenerated);
    j.attribute("cognitive_complexity", counts.cognitive);
    j.attribute("conditional_active", counts.conditionalActive);
    j.attribute("dereferences", counts.dereferences);
    j.attribute("exit_point_count", counts.exitPoints);
    j.attribute("global_accesses", counts.globalAccesses);
    j.attribute("continuation_count", counts.continuations);
    j.attribute("local_variable_count", counts.locals);
    j.attribute("macro_body", counts.macroBody);
    j.attributeBegin("macro_trace_coverage");
    macroTraceCoverage(j, counts);
    j.attributeEnd();
    j.attribute("mutations", counts.mutations);
    j.attribute("nesting", counts.nesting);
    j.attribute("register_access_count", counts.registerAccesses);
    j.attribute("source", counts.source);
    j.attribute("statements", counts.statements);
    j.attribute("status", "available");
    j.attribute("total", counts.total);
    j.attribute("unresolved", counts.unresolved);
    j.attribute("volatile_access_count", counts.volatileAccesses);
  });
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

// ADR-071: registration patterns, identifier characters and `*`; sorted and
// distinct.
std::optional<std::vector<std::string>>
patterns(const llvm::json::Array *array) {
  auto result = strings(array, false);
  if (!result)
    return std::nullopt;
  for (const auto &pattern : *result)
    if (!llvm::all_of(pattern, [](char c) {
          return llvm::isAlnum(c) || c == '_' || c == '*';
        }))
      return std::nullopt;
  llvm::sort(*result);
  result->erase(std::unique(result->begin(), result->end()), result->end());
  return result;
}

std::optional<lcm::ProfileInput> profileInput(const llvm::json::Object &request,
                                              llvm::StringRef path) {
  const auto directory = request.getString("directory");
  const auto root = request.getString("root");
  auto arguments = strings(request.getArray("arguments"), false);
  auto systemIncludes = strings(request.getArray("system_include"), true);
  auto registerTypes = patterns(request.getArray("register_types"));
  auto registerVariables = patterns(request.getArray("register_variables"));
  const auto absolute = [](std::optional<llvm::StringRef> text) {
    return text && !text->contains('\0') && llvm::sys::path::is_absolute(*text);
  };
  if (request.size() != 9 || !absolute(directory) || !absolute(root) ||
      !llvm::sys::path::is_absolute(path) || !arguments || arguments->empty() ||
      !systemIncludes || !registerTypes || !registerVariables)
    return std::nullopt;
  return lcm::ProfileInput{
      path.str(),
      directory->str(),
      std::move(*arguments),
      std::move(*systemIncludes),
      root->str(),
      {std::move(*registerTypes), std::move(*registerVariables)}};
}

// ADR-026: a function's points per macro definition, each distinct list of the
// unit's readings of it (ADR-083).
void macroPointsAttribute(
    OStream &j,
    const std::vector<std::vector<lcm::MacroContribution>> &readings) {
  j.attributeArray("macro_points", [&] {
    for (const auto &contributions : readings)
      j.array([&] {
        for (const auto &c : contributions)
          j.object([&] {
            j.attribute("continuations", c.continuations);
            j.attribute("definition", static_cast<int64_t>(c.definition));
            j.attribute("expressions", c.expressions);
            j.attribute("file", static_cast<int64_t>(c.file));
            j.attribute("resolved", c.resolved);
            j.attribute("statements", c.statements);
            j.attribute("unresolved", c.unresolved);
          });
      });
  });
}

// ADR-026: [definition, file, offset] per reference.
void macroReferences(OStream &j, llvm::StringRef key,
                     const std::vector<lcm::MacroReference> &references) {
  j.attributeArray(key, [&] {
    for (const auto &reference : references)
      j.array([&] {
        j.value(static_cast<int64_t>(reference.definition));
        j.value(static_cast<int64_t>(reference.at.first));
        j.value(static_cast<int64_t>(reference.at.second));
      });
  });
}

// ADR-029: [definition, file, offset, produced, written, depth] per
// expansion at a source call position, and whether an argument for a
// multiply expanded parameter changes state (ADR-032).
void macroExpansions(OStream &j,
                     const std::vector<lcm::MacroExpansion> &expansions) {
  j.attributeArray("expansions", [&] {
    for (const auto &expansion : expansions)
      j.array([&] {
        j.value(static_cast<int64_t>(expansion.definition));
        j.value(static_cast<int64_t>(expansion.at.first));
        j.value(static_cast<int64_t>(expansion.at.second));
        j.value(static_cast<int64_t>(expansion.produced));
        j.value(static_cast<int64_t>(expansion.written));
        j.value(static_cast<int64_t>(expansion.depth));
        j.value(expansion.sideEffect);
      });
  });
}

// ADR-068: the interrupt handler facts of a function definition.
void interruptObject(OStream &j, const lcm::Interrupt &interrupt) {
  j.object([&] {
    j.attributeArray("attributes", [&] {
      for (const auto &attribute : interrupt.attributes)
        j.value(attribute);
    });
    j.attribute("ignored_attribute", interrupt.ignoredAttribute);
  });
}

// ADR-085.
void variableReferences(OStream &j,
                        const std::vector<lcm::VariableReferenceRecord> &all) {
  const auto usage = [](lcm::VariableUse use) {
    switch (use) {
    case lcm::VariableUse::Read:
      return "read";
    case lcm::VariableUse::Write:
      return "write";
    case lcm::VariableUse::ReadWrite:
      return "read_write";
    case lcm::VariableUse::AddressConst:
      return "address_const";
    case lcm::VariableUse::Address:
      return "address";
    }
    llvm_unreachable("a use of a variable");
  };
  j.array([&] {
    for (const auto &reference : all)
      j.object([&] {
        j.attributeBegin("definition");
        if (reference.definition)
          j.value(static_cast<int64_t>(*reference.definition));
        else
          j.value(nullptr);
        j.attributeEnd();
        j.attribute("external_linkage", reference.externalLinkage);
        j.attribute("name", reference.name);
        // ADR-109.
        j.attributeArray("positions", [&] {
          for (const auto &position : reference.positions)
            j.object([&] {
              j.attributeArray("at", [&] {
                for (const auto &[file, line] : position.at)
                  j.array([&] {
                    j.value(static_cast<int64_t>(file));
                    j.value(static_cast<int64_t>(line));
                  });
              });
              j.attribute("macro", position.macro);
            });
        });
        j.attribute("usage", usage(reference.use));
      });
  });
}

// ADR-119.
void fingerprints(OStream &j, const std::vector<std::string> &compiled) {
  j.attributeArray("compiled", [&] {
    for (const auto &sha256 : compiled)
      j.value(sha256);
  });
}

// The fields "calls" to "macro_points" of one function.
void functionEffect(OStream &j, const lcm::FunctionEffect &function) {
  j.attributeBegin("calls");
  if (function.calls)
    callsObject(j, *function.calls);
  else
    j.value(nullptr);
  j.attributeEnd();
  fingerprints(j, function.compiled);
  j.attributeArray("definitions", [&] {
    for (const auto &definition : function.definitions)
      j.object([&] {
        j.attribute("internal_linkage", definition.internalLinkage);
        j.attributeBegin("interrupt");
        interruptObject(j, definition.interrupt);
        j.attributeEnd();
        j.attribute("name", definition.name);
      });
  });
  effectiveAttribute(j, function.value);
  macroPointsAttribute(j, function.macros);
}

// The E of one analyzed file's functions, as fields of its record up to
// "macros" (effectRecordTail writes the rest). They interleave with the
// record's own fields in key order: `before` writes the record's fields that
// sort before "effective_only", `middle` those between "functions" and
// "includes".
template <typename Before, typename Middle>
void effectRecord(OStream &j, const lcm::FileEffects &effects, Before before,
                  Middle middle) {
  before();
  j.attributeArray("effective_only", [&] {
    for (const auto &function : effects.effectiveOnly)
      j.object([&] {
        j.attributeBegin("braces");
        if (const auto &b = function.braces)
          braces(j, *b);
        else
          j.value(nullptr);
        j.attributeEnd();
        functionEffect(j, function);
        rangeAttribute(j, "source_range", function.range);
        j.attributeBegin("variable_references");
        variableReferences(j, function.variables);
        j.attributeEnd();
      });
  });
  // ADR-107.
  j.attributeBegin("enums");
  if (const auto &enums = effects.enums)
    j.array([&] {
      for (const auto &one : *enums)
        j.object([&] {
          j.attributeArray("constants", [&] {
            for (const auto &constant : one.constants)
              j.object([&] {
                j.attribute("name", constant.name);
                j.attribute("value", constant.value);
              });
          });
          j.attributeBegin("name");
          if (one.name)
            j.value(*one.name);
          else
            j.value(nullptr);
          j.attributeEnd();
          positionAttribute(j, "position", one.position);
          j.attribute("signed", one.isSigned);
          j.attribute("size_bits", one.sizeBits);
        });
    });
  else
    j.value(nullptr);
  j.attributeEnd();
  // ADR-069.
  j.attributeBegin("findings");
  if (const auto &findings = effects.findings)
    j.array([&] {
      for (const auto &finding : *findings)
        j.object([&] {
          j.attributeBegin("function");
          if (const auto &record = finding.function)
            j.object([&] {
              j.attribute("effective_only", record->effectiveOnly);
              j.attribute("file", static_cast<int64_t>(record->file));
              j.attribute("index", static_cast<int64_t>(record->index));
            });
          else
            j.value(nullptr);
          j.attributeEnd();
          j.attributeBegin("macro");
          if (finding.macro)
            j.value(*finding.macro);
          else
            j.value(nullptr);
          j.attributeEnd();
          j.attribute("message", finding.message);
          j.attribute("option", finding.option);
          positionAttribute(j, "position", finding.position);
        });
    });
  else
    j.value(nullptr);
  j.attributeEnd();
  j.attributeArray("functions", [&] {
    for (const auto &function : effects.source)
      j.object([&] {
        functionEffect(j, function);
        j.attributeBegin("variable_references");
        variableReferences(j, function.variables);
        j.attributeEnd();
      });
  });
  middle();
  // ADR-035: [position, target] per processed include directive.
  j.attributeBegin("includes");
  if (const auto &includes = effects.includes)
    j.array([&] {
      for (const auto &include : *includes)
        j.object([&] {
          positionAttribute(j, "position", include.position);
          j.attributeObject("target", [&] {
            if (const auto *file = std::get_if<unsigned>(&include.target))
              j.attribute("file", static_cast<int64_t>(*file));
            else
              j.attribute("external", std::get<std::string>(include.target));
          });
        });
    });
  else
    j.value(nullptr);
  j.attributeEnd();
  // ADR-085.
  j.attributeBegin("initializer_references");
  if (effects.initializers)
    variableReferences(j, *effects.initializers);
  else
    j.value(nullptr);
  j.attributeEnd();
  j.attributeBegin("macros");
  if (const auto &uses = effects.macros)
    j.object([&] {
      const auto definitions = [&](llvm::StringRef key,
                                   const std::vector<unsigned> &list) {
        j.attributeArray(key, [&] {
          for (const auto definition : list)
            j.value(static_cast<int64_t>(definition));
        });
      };
      macroExpansions(j, uses->expansions);
      definitions("redefined", uses->redefined);
      macroReferences(j, "references", uses->references);
      definitions("skipped", uses->skipped);
      definitions("tested", uses->tested);
      macroReferences(j, "unresolved_expansions", uses->unresolvedExpansions);
    });
  else
    j.value(nullptr);
  j.attributeEnd();
}

// ADR-107.
void memberType(OStream &j, const lcm::MemberType &type) {
  const auto kind = [&] {
    switch (type.kind) {
    case lcm::TypeKind::SignedInteger:
      return "signed_integer";
    case lcm::TypeKind::UnsignedInteger:
      return "unsigned_integer";
    case lcm::TypeKind::Boolean:
      return "boolean";
    case lcm::TypeKind::Floating:
      return "floating";
    case lcm::TypeKind::Pointer:
      return "pointer";
    case lcm::TypeKind::Enum:
      return "enum";
    case lcm::TypeKind::Struct:
      return "struct";
    case lcm::TypeKind::Union:
      return "union";
    case lcm::TypeKind::Other:
      return "other";
    }
    llvm_unreachable("a kind of a type");
  };
  j.object([&] {
    j.attributeArray("dimensions", [&] {
      for (const auto length : type.dimensions)
        if (length)
          j.value(*length);
        else
          j.value(nullptr);
    });
    j.attribute("element_bits", type.elementBits);
    j.attribute("kind", kind());
    j.attribute("spelling", type.spelling);
    j.attributeBegin("target");
    if (const auto &target = type.target)
      j.array([&] {
        for (const auto part : *target)
          j.value(static_cast<int64_t>(part));
      });
    else
      j.value(nullptr);
    j.attributeEnd();
  });
}

// The fields of FileEffects that sort after "macros".
template <typename Between>
void effectRecordTail(OStream &j, const lcm::FileEffects &effects,
                      Between between) {
  // ADR-059.
  j.attributeBegin("records");
  if (const auto &records = effects.records)
    j.array([&] {
      for (const auto &record : *records)
        j.object([&] {
          j.attribute("array_dimension_max", record.dimensions);
          j.attribute("bit_field_count", record.bitFields);
          // ADR-080.
          j.attributeObject("layout", [&] {
            j.attribute("alignment_bytes", record.layout.alignmentBytes);
            j.attribute("byte_order",
                        record.layout.bigEndian ? "big" : "little");
            j.attributeArray("members", [&] {
              for (const auto &member : record.layout.members)
                j.object([&] {
                  j.attribute("bit_field", member.bitField);
                  j.attributeBegin("name");
                  if (member.name)
                    j.value(*member.name);
                  else
                    j.value(nullptr);
                  j.attributeEnd();
                  j.attribute("offset_bits", member.offsetBits);
                  j.attribute("size_bits", member.sizeBits);
                  j.attributeBegin("type");
                  memberType(j, member.type);
                  j.attributeEnd();
                });
            });
            j.attribute("size_bytes", record.layout.sizeBytes);
            // ADR-112.
            j.attributeArray("typedef_names", [&] {
              for (const auto &name : record.layout.typedefNames)
                j.value(name);
            });
          });
          j.attribute("member_count", record.members);
          j.attribute("nesting_depth", record.nesting);
          j.attribute("pointer_indirection_max", record.pointers);
          positionAttribute(j, "position", record.position);
          j.attributeArray("targets", [&] {
            for (const auto &target : record.targets)
              j.object([&] {
                for (const auto &[name, at] :
                     {std::pair{"member", target.member},
                      std::pair{"target", target.target}})
                  j.attributeArray(name, [&] {
                    for (const auto part : at)
                      j.value(static_cast<int64_t>(part));
                  });
              });
          });
        });
    });
  else
    j.value(nullptr);
  j.attributeEnd();
  j.attributeBegin("selected_arms");
  if (effects.selectedArms)
    j.array([&] {
      for (const auto arm : *effects.selectedArms)
        j.value(static_cast<int64_t>(arm));
    });
  else
    j.value(nullptr);
  j.attributeEnd();
  between();
  // ADR-055.
  j.attributeBegin("symbol_references");
  if (const auto &references = effects.references)
    j.array([&] {
      for (const auto &reference : *references)
        j.object([&] {
          j.attributeBegin("definition");
          if (reference.definition)
            j.value(static_cast<int64_t>(*reference.definition));
          else
            j.value(nullptr);
          j.attributeEnd();
          j.attribute("external_linkage", reference.externalLinkage);
          j.attribute("name", reference.name);
          j.attribute("use", reference.use == lcm::FileReferenceUse::Call
                                 ? "call"
                                 : "address");
        });
    });
  else
    j.value(nullptr);
  j.attributeEnd();
  // ADR-064.
  j.attributeBegin("type_declarations");
  if (const auto &types = effects.typeDeclarations)
    j.object([&] {
      j.attribute("fixed_width", types->fixedWidth);
      j.attribute("integers", types->integers);
    });
  else
    j.value(nullptr);
  j.attributeEnd();
  j.attributeBegin("undefined_macros");
  if (effects.undefinedMacros)
    j.array([&] {
      for (const auto &name : *effects.undefinedMacros)
        j.value(name);
    });
  else
    j.value(nullptr);
  j.attributeEnd();
  j.attributeBegin("unresolved_expansion_count");
  if (effects.unresolvedExpansions)
    j.value(*effects.unresolvedExpansions);
  else
    j.value(nullptr);
  j.attributeEnd();
  // ADR-102.
  j.attributeBegin("unseen_identifiers");
  if (effects.unseenIdentifiers)
    j.array([&] {
      for (const auto &[begin, end] : *effects.unseenIdentifiers)
        j.array([&] {
          j.value(static_cast<int64_t>(begin));
          j.value(static_cast<int64_t>(end));
        });
    });
  else
    j.value(nullptr);
  j.attributeEnd();
  // ADR-105.
  j.attributeBegin("variable_declarations");
  if (const auto &declarations = effects.declarations)
    j.array([&] {
      for (const auto &one : *declarations)
        j.object([&] {
          j.attributeBegin("definition");
          if (one.definition)
            j.value(static_cast<int64_t>(*one.definition));
          else
            j.value(nullptr);
          j.attributeEnd();
          j.attribute("name", one.name);
        });
    });
  else
    j.value(nullptr);
  j.attributeEnd();
  // ADR-051.
  j.attributeBegin("variable_definitions");
  if (const auto &variables = effects.variables)
    j.array([&] {
      for (const auto &variable : *variables)
        j.object([&] {
          fingerprints(j, variable.compiled);
          j.attribute("const", variable.isConst);
          j.attribute("internal_linkage", variable.internalLinkage);
          j.attribute("kept", variable.kept);
          j.attribute("macro", variable.macro);
          j.attribute("name", variable.name);
          positionAttribute(j, "position", variable.position);
          j.attribute("volatile", variable.isVolatile);
        });
    });
  else
    j.value(nullptr);
  j.attributeEnd();
}

// ADR-056: the unit's file-system questions and what else its result
// depends on.
void readRecord(OStream &j, const lcm::ReadRecord &record) {
  j.attributeObject("read_record", [&] {
    j.attributeArray("environment", [&] {
      for (const auto &variable : record.environment)
        j.object([&] {
          j.attribute("name", variable.name);
          j.attributeBegin("value");
          if (variable.value)
            j.value(*variable.value);
          else
            j.value(nullptr);
          j.attributeEnd();
        });
    });
    j.attributeArray("probes", [&] {
      for (const auto &probe : record.probes)
        j.object([&] {
          j.attributeObject("answer", [&] {
            switch (probe.answer) {
            case lcm::ProbeAnswer::File:
              j.attribute("kind", "file");
              j.attribute("sha256", "sha256:" + probe.value);
              break;
            case lcm::ProbeAnswer::Missing:
              j.attribute("kind", "missing");
              break;
            case lcm::ProbeAnswer::Directory:
              j.attribute("kind", "directory");
              break;
            case lcm::ProbeAnswer::RealPath:
              j.attribute("kind", "real_path");
              j.attribute("path", probe.value);
              break;
            case lcm::ProbeAnswer::Listing:
              j.attribute("kind", "listing");
              j.attribute("sha256", "sha256:" + probe.value);
              break;
            }
          });
          j.attribute("path", probe.path);
        });
    });
    j.attributeArray("uncacheable", [&] {
      for (const auto reason : record.uncacheable)
        switch (reason) {
        case lcm::Uncacheable::Date:
          j.value("date");
          break;
        case lcm::Uncacheable::Time:
          j.value("time");
          break;
        case lcm::Uncacheable::Timestamp:
          j.value("timestamp");
          break;
        }
    });
  });
}

void profileRecord(OStream &j, const lcm::ProfileAnalysis &analysis) {
  j.object([&] {
    effectRecord(
        j, analysis,
        [&] {
          j.attributeArray("dependencies", [&] {
            for (const auto &dependency : analysis.dependencies)
              j.object([&] {
                j.attribute("path", dependency.path);
                j.attribute("sha256", "sha256:" + dependency.sha256);
              });
          });
          j.attributeArray("diagnostics", [&] {
            for (const auto &diagnostic : analysis.diagnostics)
              j.object([&] {
                j.attribute("code", diagnosticName(diagnostic.code));
                if (diagnostic.position) {
                  j.attribute("column", static_cast<int64_t>(
                                            diagnostic.position->second));
                  j.attribute("line",
                              static_cast<int64_t>(diagnostic.position->first));
                }
                j.attribute("message", diagnostic.message);
                if (diagnostic.path)
                  j.attribute("path", *diagnostic.path);
                j.attribute("severity", diagnostic.error ? "error" : "warning");
              });
          });
        },
        [&] {
          j.attributeArray("headers", [&] {
            for (const auto &header : analysis.headers)
              j.object([&] {
                effectRecord(j, header.effects, [] {}, [] {});
                j.attribute("path", header.path);
                effectRecordTail(j, header.effects, [&] {
                  j.attribute("sha256", "sha256:" + header.sha256);
                });
              });
          });
        });
    readRecord(j, analysis.read);
    j.attribute("reads_complete", analysis.readsComplete);
    effectRecordTail(j, analysis, [&] {
      j.attribute("status", analysis.complete() ? "complete" : "partial");
    });
  });
}

void sourceFunction(OStream &j, const lcm::SourceFunction &function) {
  const auto failure = structureFailure(function.complexity);
  const char *structure = failure ? failure->reason : nullptr;
  const auto &metric = function.complexity;
  // Same directive scan as the file's P metrics, over the function's range.
  const auto &fp = function.pp;
  // ADR-039: the same reason as S_COMPLEXITY, or the points of one token
  // vary between the arms that read it.
  const char *cognitive =
      structure ? structure
      : metric.cognitiveVaries ? "unproven_source_structure"
                               : nullptr;
  j.object([&] {
    j.attributeBegin("arm_names");
    if (function.armNames.empty()) {
      j.value(nullptr);
    } else {
      j.arrayBegin();
      for (const auto &name : function.armNames)
        j.value(name);
      j.arrayEnd();
    }
    j.attributeEnd();
    j.attributeBegin("braces");
    braces(j, function.braces);
    j.attributeEnd();
    measurementAttribute(j, "cognitive_complexity", metric.cognitive, cognitive);
    j.attributeArray("condition_path", [&] {
      for (auto arm : function.conditionPath)
        position(j, arm);
    });
    // ADR-027: the arms that start in the function's range.
    j.attributeArray("conditional_arms", [&] {
      j.value(static_cast<int64_t>(function.armsBegin));
      j.value(static_cast<int64_t>(function.armsEnd));
    });
    measurementAttribute(j, "continuation_count", metric.continuations,
                         structure);
    // ADR-052: the counts the reader takes HALSTEAD_VOLUME from.
    j.attribute("halstead_length", function.halsteadLength);
    j.attribute("halstead_vocabulary", function.halsteadVocabulary);
    j.attributeBegin("name");
    if (function.name)
      j.value(*function.name);
    else
      j.value(nullptr);
    j.attributeEnd();
    measurementAttribute(j, "nesting_depth", metric.nesting, structure);
    measurementAttribute(j, "p_complexity", fp.complexity, fp.complexityReason);
    j.attributeBegin("parameter_count");
    if (function.parameters)
      measurement(j, *function.parameters);
    else
      measurement(j, 0, "ambiguous_source_range");
    j.attributeEnd();
    measurementAttribute(j, "pp_branch_count", fp.branches);
    measurementAttribute(j, "pp_depth", fp.depth, fp.depthReason);
    measurementAttribute(j, "pp_elif_count", fp.elifs);
    j.attribute("range_sloc", function.rangeSloc);
    measurementAttribute(j, "return_count", metric.returns, structure);
    measurementAttribute(j, "s_branch_count", metric.branches, structure);
    measurementAttribute(j, "s_complexity", metric.value.value_or(0),
                         structure);
    measurementAttribute(j, "s_condition_count", metric.conditions, structure);
    measurementAttribute(j, "s_loop_count", metric.loops, structure);
    j.attribute("signature", function.signature);
    rangeAttribute(j, "source_range", function.range);
    measurementAttribute(j, "statement_count", metric.statements, structure);
    j.attribute("written_sha256", function.written);
  });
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
  std::optional<lcm::SourceIndex> sourceOnly;
  const lcm::SourceIndex &source =
      profileRequest ? indexed.emplace(text.str()).index()
                     : sourceOnly.emplace(lcm::indexSource(text));
  const auto &lines = source.lines;
  const auto &pp = source.pp;

  // These are common source-only diagnostics, independent of a profile's
  // PP and AST status: the index's, then one per function whose S structure
  // is unknown. Keep the existing source order (including ties).
  auto diagnostics = source.diagnostics;
  for (const auto &function : source.functions) {
    if (const auto failure = structureFailure(function.complexity))
      diagnostics.push_back({failure->code, failure->message,
                             function.complexity.failure->range});
    else if (const auto &varies = function.complexity.cognitiveVaries)
      diagnostics.push_back(
          {"source_cognitive_varying_points",
           "A token's points for COGNITIVE_COMPLEXITY vary across conditional "
           "arms",
           *varies});
  }
  std::stable_sort(diagnostics.begin(), diagnostics.end(),
                   [](const auto &a, const auto &b) {
                     return a.range.start < b.range.start;
                   });

  std::string serialized;
  llvm::raw_string_ostream out(serialized);
  OStream j(out);
  j.object([&] {
    j.attribute("clang_version", CLANG_VERSION_STRING);
    j.attributeArray("diagnostics", [&] {
      for (const auto &diagnostic : diagnostics)
        j.object([&] {
          j.attribute("code", diagnostic.code);
          j.attribute("message", diagnostic.message);
          rangeAttribute(j, "source_range", diagnostic.range);
        });
    });
    j.attribute("directive_count", pp.directives);
    // ADR-047 PP_CONDITIONAL_RATIO: the lines of the include guard's group
    // are not an arm; Clang decides whether the file has one.
    j.attribute("conditional_sloc",
                source.conditional.opensWithGuardShape &&
                        lcm::clangRecognizesIncludeGuard(text)
                    ? source.conditional.outsideFirstGroup
                    : source.conditional.inAnyArm);
    // FUNCTION_COUNT: unknown when the scan could not establish the file's
    // function set, so the file's function aggregates are not claimed
    // (ADR-019).
    const char *functionsUnknown = nullptr;
    switch (source.boundaries) {
    case lcm::BoundaryLoss::None:
      break;
    case lcm::BoundaryLoss::StateLimit:
      functionsUnknown = "analysis_limit_exceeded";
      break;
    case lcm::BoundaryLoss::Ambiguous:
      functionsUnknown = "ambiguous_source_range";
      break;
    case lcm::BoundaryLoss::Unsupported:
      functionsUnknown = "unproven_source_structure";
      break;
    }
    measurementAttribute(j, "function_count",
                         static_cast<int64_t>(source.functions.size()),
                         functionsUnknown);
    j.attributeArray("functions", [&] {
      for (const auto &function : source.functions)
        sourceFunction(j, function);
    });
    j.attribute("input_hash",
                "sha256:" + llvm::toHex(digest, /*LowerCase=*/true));
    // ADR-114.
    j.attributeArray("macro_bodies", [&] {
      for (const auto &body : source.macroBodies)
        j.array([&] {
          j.value(body.name);
          j.value(static_cast<int64_t>(body.begin));
          j.value(static_cast<int64_t>(body.end));
        });
    });
    // ADR-026: every #define with a name, in source order.
    j.attributeArray("macros", [&] {
      for (const auto &macro : source.macros)
        j.object([&] {
          j.attribute("function_like", macro.functionLike);
          // ADR-032: like parameter_count.
          j.attributeBegin("multiple_evaluation");
          if (!macro.functionLike)
            j.value(nullptr);
          else if (macro.parameters)
            measurement(j, macro.multipleEvaluation);
          else
            measurement(j, 0, "unproven_source_structure");
          j.attributeEnd();
          j.attribute("name", macro.name);
          positionAttribute(j, "name_position", macro.namePosition);
          j.attributeBegin("parameter_count");
          if (!macro.functionLike)
            j.value(nullptr);
          else if (macro.parameters)
            measurement(j, *macro.parameters);
          else
            measurement(j, 0, "unproven_source_structure");
          j.attributeEnd();
          rangeAttribute(j, "source_range", macro.range);
        });
    });
    // ADR-119.
    j.attributeArray("outside", [&] {
      for (const auto &element : source.outside)
        j.object([&] {
          j.attribute("end_line", static_cast<int64_t>(element.endLine));
          j.attribute("sha256", element.sha256);
          j.attribute("start_line", static_cast<int64_t>(element.startLine));
        });
    });
    j.attributeBegin("profile");
    if (profileRequest)
      profileRecord(j, lcm::analyzeProfile(*profileRequest, *indexed));
    else
      j.value(nullptr);
    j.attributeEnd();
    // ADR-054: the struct/union definitions of the file (all arms), nested
    // ones included; the count is unknown when a body's braces pair
    // differently in different arms.
    measurementAttribute(j, "record_count",
                         static_cast<int64_t>(source.records.size()),
                         source.recordsUndetermined
                             ? "unproven_source_structure"
                             : nullptr);
    j.attributeArray("records", [&] {
      for (const auto &record : source.records)
        j.object([&] {
          const auto shape = [&](int64_t lcm::RecordShape::*field) {
            if (record.shape)
              measurement(j, (*record.shape).*field);
            else
              measurement(j, 0, "unproven_source_structure");
          };
          j.attributeBegin("aliases");
          if (record.aliases)
            j.array([&] {
              for (const auto &alias : *record.aliases)
                j.value(alias);
            });
          else
            j.value(nullptr);
          j.attributeEnd();
          j.attributeBegin("array_dimension_max");
          shape(&lcm::RecordShape::dimensions);
          j.attributeEnd();
          j.attribute("kind", record.isUnion ? "union" : "struct");
          j.attributeBegin("member_count");
          shape(&lcm::RecordShape::members);
          j.attributeEnd();
          j.attributeBegin("name");
          if (record.name)
            j.value(*record.name);
          else
            j.value(nullptr);
          j.attributeEnd();
          j.attributeBegin("pointer_indirection_max");
          shape(&lcm::RecordShape::pointers);
          j.attributeEnd();
          positionAttribute(j, "position", record.position);
          rangeAttribute(j, "source_range", record.range);
        });
    });
    j.attribute("result_version", kResultVersion);
    j.attributeArray("values", [&] {
      sourceMetricValue(j, "LOC", "S", lines.loc);
      sourceMetricValue(j, "BLOC", "S", lines.bloc);
      sourceMetricValue(j, "CLOC", "S", lines.cloc);
      sourceMetricValue(j, "SLOC", "S", lines.sloc);
      sourceMetricValue(j, "PP_BRANCH_COUNT", "P", pp.branches);
      sourceMetricValue(j, "PP_ELIF_COUNT", "P", pp.elifs);
      sourceMetricValue(j, "PP_DEPTH", "P", pp.depth, pp.depthReason);
      sourceMetricValue(j, "P_COMPLEXITY", "P", pp.complexity,
                        pp.complexityReason);
      // Lexical counts of the same directive scan; names in unscannable
      // directives make the dependency set unknown like P_COMPLEXITY.
      sourceMetricValue(j, "PP_DEPENDENCY_COUNT", "P", pp.dependencies,
                        pp.complexityReason);
      sourceMetricValue(j, "M_DEFINITION_COUNT", "M", pp.definitions);
    });
    // ADR-102.
    j.attributeArray("written_identifiers", [&] {
      for (const auto &identifier : source.identifiers)
        j.array([&] {
          j.value(identifier.name);
          j.value(static_cast<int64_t>(identifier.line));
          if (identifier.function)
            j.value(static_cast<int64_t>(*identifier.function));
          else
            j.value(nullptr);
        });
    });
  });
  out.flush();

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
