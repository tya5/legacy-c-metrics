#include "effective_ast/interrupts.h"

#include "clang/AST/Attr.h"
#include "clang/AST/Decl.h"
#include "clang/AST/Stmt.h"
#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/DiagnosticSema.h"
#include "clang/Basic/IdentifierTable.h"
#include "clang/Basic/SourceManager.h"
#include "llvm/ADT/STLExtras.h"

#include <algorithm>
#include <optional>
#include <string>

namespace lcm {
namespace {

using namespace clang;

// ADR-092: the names of "Common Function Attributes" in the GCC 15.2 manual,
// https://gcc.gnu.org/onlinedocs/gcc-15.2.0/gcc/Common-Function-Attributes.html
// (GCC 16 merged that section into one for functions, variables and types).
// `interrupt` and `interrupt_handler`, which the section only refers to the
// target's sections for, are left out: they are about interrupts.
constexpr llvm::StringLiteral kCommonFunctionAttributes[] = {
    "access",
    "alias",
    "aligned",
    "alloc_align",
    "alloc_size",
    "always_inline",
    "artificial",
    "assume_aligned",
    "cold",
    "const",
    "constructor",
    "copy",
    "deprecated",
    "destructor",
    "error",
    "expected_throw",
    "externally_visible",
    "fd_arg",
    "fd_arg_read",
    "fd_arg_write",
    "flatten",
    "format",
    "format_arg",
    "gnu_inline",
    "hot",
    "ifunc",
    "leaf",
    "malloc",
    "no_address_safety_analysis",
    "no_icf",
    "no_instrument_function",
    "no_profile_instrument_function",
    "no_reorder",
    "no_sanitize",
    "no_sanitize_address",
    "no_sanitize_coverage",
    "no_sanitize_thread",
    "no_sanitize_undefined",
    "no_split_stack",
    "no_stack_limit",
    "no_stack_protector",
    "noclone",
    "noinline",
    "noipa",
    "nonnull",
    "nonnull_if_nonzero",
    "noplt",
    "noreturn",
    "nothrow",
    "null_terminated_string_arg",
    "optimize",
    "patchable_function_entry",
    "pure",
    "reproducible",
    "retain",
    "returns_nonnull",
    "returns_twice",
    "section",
    "sentinel",
    "simd",
    "stack_protect",
    "symver",
    "tainted_args",
    "target",
    "target_clones",
    "unavailable",
    "unsequenced",
    "unused",
    "used",
    "visibility",
    "warn_unused_result",
    "warning",
    "weak",
    "weakref",
    "zero_call_used_regs",
};

// The attribute a warning of those groups is about: its first argument, except
// where Clang's message has the name in its own text.
llvm::StringRef warnedAttribute(const Diagnostic &diagnostic) {
  switch (diagnostic.getID()) {
  case diag::warn_attribute_nonnull_no_pointers:
  case diag::warn_attribute_nonnull_parm_no_args:
    return "nonnull";
  case diag::warn_attribute_sentinel_named_arguments:
  case diag::warn_attribute_sentinel_not_variadic:
    return "sentinel";
  case diag::warn_gnu_inline_attribute_requires_inline:
    return "gnu_inline";
  case diag::warn_const_attr_with_pure_attr:
  case diag::warn_pure_function_returns_void: // `pure` or `const`.
    return "pure";
  case diag::warn_unsupported_target_attribute:
    return "target";
  case diag::warn_attribute_cmse_entry_static:
    return "cmse_nonsecure_entry";
  case diag::warn_nocf_check_attribute_ignored:
    return "nocf_check";
  case diag::warn_interrupt_attribute_invalid:
  case diag::warn_riscv_repeated_interrupt_attribute:
    return "interrupt";
  default:
    break;
  }
  if (diagnostic.getNumArgs() == 0)
    return {};
  switch (diagnostic.getArgKind(0)) {
  case DiagnosticsEngine::ak_identifierinfo:
    return diagnostic.getArgIdentifier(0)->getName();
  case DiagnosticsEngine::ak_std_string:
    return diagnostic.getArgStdStr(0);
  case DiagnosticsEngine::ak_c_string:
    return diagnostic.getArgCStr(0);
  case DiagnosticsEngine::ak_attr:
    return reinterpret_cast<const Attr *>(diagnostic.getRawArg(0))
        ->getAttrName()
        ->getName();
  default:
    return {};
  }
}

std::string quoted(llvm::StringRef name, llvm::StringRef argument) {
  return (name + "(\"" + argument + "\")").str();
}

std::string numbered(llvm::StringRef name, unsigned number) {
  return (name + "(" + llvm::Twine(number) + ")").str();
}

// The attribute as written for an interrupt handler: its name and its
// arguments. An ARM `interrupt` without a type has none.
std::optional<std::string> handlerAttribute(const Attr &attr) {
  if (const auto *arm = llvm::dyn_cast<ARMInterruptAttr>(&attr)) {
    const llvm::StringRef type =
        ARMInterruptAttr::ConvertInterruptTypeToStr(arm->getInterrupt());
    return type.empty() ? std::string("interrupt") : quoted("interrupt", type);
  }
  if (const auto *riscv = llvm::dyn_cast<RISCVInterruptAttr>(&attr))
    return quoted("interrupt", RISCVInterruptAttr::ConvertInterruptTypeToStr(
                                   riscv->getInterrupt()));
  if (llvm::isa<AnyX86InterruptAttr>(attr) || llvm::isa<AVRInterruptAttr>(attr))
    return std::string("interrupt");
  if (llvm::isa<AVRSignalAttr>(attr))
    return std::string("signal");
  if (const auto *msp430 = llvm::dyn_cast<MSP430InterruptAttr>(&attr))
    return numbered("interrupt", msp430->getNumber());
  if (const auto *m68k = llvm::dyn_cast<M68kInterruptAttr>(&attr))
    return numbered("interrupt", m68k->getNumber());
  return std::nullopt;
}

// Is `at` in the declaration `decl` (ADR-068 supplement): its expansion range,
// for a definition only the part before the body, so that a warning about an
// attribute in the body is not one about the function.
bool within(const SourceManager &sm, const FunctionDecl &decl,
            SourceLocation at) {
  const auto range = sm.getExpansionRange(decl.getSourceRange());
  const auto begin = sm.getDecomposedLoc(range.getBegin());
  const auto end = sm.getDecomposedLoc(range.getEnd());
  const auto [file, offset] = sm.getDecomposedLoc(sm.getExpansionLoc(at));
  if (file != begin.first || file != end.first || offset < begin.second ||
      end.second < offset)
    return false;
  return !decl.doesThisDeclarationHaveABody() ||
         sm.isBeforeInTranslationUnit(at, decl.getBody()->getBeginLoc());
}

} // namespace

std::optional<AttributeWarning>
attributeWarningOf(const Diagnostic &diagnostic) {
  llvm::StringRef name = warnedAttribute(diagnostic);
  if (name.size() > 4 && name.startswith("__") && name.endswith("__"))
    name = name.drop_front(2).drop_back(2);
  if (llvm::is_contained(kCommonFunctionAttributes, name))
    return std::nullopt;
  return AttributeWarning{diagnostic.getLocation(), name.str()};
}

Interrupt interruptOf(const SourceManager &sm, const FunctionDecl &definition,
                      llvm::ArrayRef<AttributeWarning> warnings,
                      DecidingAttributes &deciding) {
  Interrupt result{{}, false};
  for (const auto *attr : definition.attrs())
    if (auto rendered = handlerAttribute(*attr))
      result.attributes.push_back(std::move(*rendered));
  std::sort(result.attributes.begin(), result.attributes.end());
  result.attributes.erase(
      std::unique(result.attributes.begin(), result.attributes.end()),
      result.attributes.end());
  for (const auto *decl : definition.redecls())
    for (const auto &warning : warnings)
      if (within(sm, *decl, warning.at)) {
        result.ignoredAttribute = true;
        deciding.emplace(warning.at.getRawEncoding(), warning.attribute);
      }
  return result;
}

} // namespace lcm
