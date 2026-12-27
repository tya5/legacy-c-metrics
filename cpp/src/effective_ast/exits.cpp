#include "effective_ast/exits.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/AST/Expr.h"
#include "clang/AST/Stmt.h"
#include "clang/AST/Type.h"
#include "clang/Analysis/CFG.h"
#include "llvm/ADT/SmallVector.h"

#include <memory>
#include <stdexcept>
#include <vector>

namespace lcm {
namespace {

using namespace clang;

// Is the callee of the call declared or typed not to return: a declaration
// with `noreturn` (`_Noreturn`, `__attribute__((noreturn))`), or a callee
// expression of a function (pointer) type that has it?
bool callNeverReturns(const CallExpr &call) {
  if (const auto *callee = call.getDirectCallee())
    if (callee->isNoReturn())
      return true;
  QualType type = call.getCallee()->getType();
  if (type->isPointerType() || type->isBlockPointerType())
    type = type->getPointeeType();
  const auto *function = type->getAs<FunctionType>();
  return function && function->getNoReturnAttr();
}

// The children of `stmt` that are evaluated: no operand of `sizeof`,
// `_Alignof` or the like, no controlling expression and no unselected
// association of `_Generic`, no unchosen operand of `__builtin_choose_expr`.
void evaluatedChildren(const Stmt &stmt,
                       llvm::SmallVectorImpl<const Stmt *> &out) {
  if (llvm::isa<UnaryExprOrTypeTraitExpr>(&stmt))
    return;
  if (const auto *generic = llvm::dyn_cast<GenericSelectionExpr>(&stmt)) {
    if (!generic->isResultDependent())
      out.push_back(generic->getResultExpr());
    return;
  }
  if (const auto *choose = llvm::dyn_cast<ChooseExpr>(&stmt)) {
    if (!choose->isConditionDependent())
      out.push_back(choose->getChosenSubExpr());
    return;
  }
  for (const auto *child : stmt.children())
    out.push_back(child);
}

// Does control reach the exit block from a block that neither returns nor
// ends in a call that does not return?
bool canFallOffTheEnd(const CFG &cfg) {
  std::vector<bool> reached(cfg.getNumBlockIDs(), false);
  llvm::SmallVector<const CFGBlock *, 32> pending{&cfg.getEntry()};
  reached[cfg.getEntry().getBlockID()] = true;
  while (!pending.empty()) {
    const auto *block = pending.pop_back_val();
    for (const auto &successor : block->succs()) {
      const auto *next = successor.getReachableBlock();
      if (next && !reached[next->getBlockID()]) {
        reached[next->getBlockID()] = true;
        pending.push_back(next);
      }
    }
  }
  for (const auto &predecessor : cfg.getExit().preds()) {
    // An edge that is unreachable only by a constant condition still names
    // its block; whether the block is reached is decided by the walk above.
    const auto *block = predecessor.getReachableBlock()
                            ? predecessor.getReachableBlock()
                            : predecessor.getPossiblyUnreachableBlock();
    if (!block || !reached[block->getBlockID()] || block->hasNoReturnElement())
      continue;
    if (!block->empty()) {
      const auto last = block->back().getAs<CFGStmt>();
      if (last && llvm::isa<ReturnStmt>(last->getStmt()))
        continue;
    }
    return true;
  }
  return false;
}

} // namespace

int64_t exitPoints(ASTContext &ctx, const FunctionDecl &fn) {
  int64_t count = 0;
  llvm::SmallVector<const Stmt *, 32> pending{fn.getBody()};
  while (!pending.empty()) {
    const auto *stmt = pending.pop_back_val();
    if (!stmt)
      continue;
    if (llvm::isa<ReturnStmt>(stmt))
      ++count;
    else if (const auto *call = llvm::dyn_cast<CallExpr>(stmt))
      if (callNeverReturns(*call))
        ++count;
    evaluatedChildren(*stmt, pending);
  }
  const auto cfg = CFG::buildCFG(&fn, fn.getBody(), &ctx, CFG::BuildOptions());
  if (!cfg)
    throw std::logic_error("Clang built no control flow graph for a function");
  return count + (canFallOffTheEnd(*cfg) ? 1 : 0);
}

} // namespace lcm
