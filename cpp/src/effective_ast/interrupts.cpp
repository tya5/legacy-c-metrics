#include "effective_ast/interrupts.h"

#include "clang/AST/Attr.h"
#include "clang/AST/Decl.h"
#include "clang/AST/Stmt.h"
#include "clang/Basic/SourceManager.h"

#include <algorithm>
#include <optional>
#include <string>

namespace lcm {
namespace {

using namespace clang;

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

Interrupt interruptOf(const SourceManager &sm, const FunctionDecl &definition,
                      llvm::ArrayRef<SourceLocation> attributeWarnings) {
  Interrupt result{{}, false};
  for (const auto *attr : definition.attrs())
    if (auto rendered = handlerAttribute(*attr))
      result.attributes.push_back(std::move(*rendered));
  std::sort(result.attributes.begin(), result.attributes.end());
  result.attributes.erase(
      std::unique(result.attributes.begin(), result.attributes.end()),
      result.attributes.end());
  for (const auto *decl : definition.redecls())
    for (const auto at : attributeWarnings)
      if (within(sm, *decl, at))
        result.ignoredAttribute = true;
  return result;
}

} // namespace lcm
