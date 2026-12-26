#include "effective_ast/cognitive.h"

#include "clang/AST/Decl.h"
#include "clang/AST/Expr.h"
#include "clang/AST/Stmt.h"
#include "llvm/ADT/SmallVector.h"

#include <algorithm>

namespace lcm {
namespace {

using namespace clang;

enum class Logical { None, And, Or };

// One step of the walk. The walk keeps its own stack: an expression tree is
// as deep as the source is long.
struct Item {
  enum class Kind {
    // `stmt` at control depth `depth`; `inExpression` when it is part of a
    // complete expression that was already started.
    Visit,
    // The operator of a `&&`/`||` whose operands were visited.
    Operator,
    // The sequence of the enclosing complete expression resumes.
    Resume
  };
  Kind kind;
  const Stmt *stmt = nullptr;
  unsigned depth = 0;
  bool inExpression = false;
  Logical logical = Logical::None;
};

Logical logicalOf(const Stmt &stmt) {
  if (const auto *e = llvm::dyn_cast<BinaryOperator>(&stmt)) {
    if (e->getOpcode() == BO_LAnd)
      return Logical::And;
    if (e->getOpcode() == BO_LOr)
      return Logical::Or;
  }
  return Logical::None;
}

} // namespace

int64_t cognitiveComplexity(const FunctionDecl &fn) {
  int64_t points = 0;
  Logical last = Logical::None;
  llvm::SmallVector<Item, 32> pending;
  const auto visit = [&](const Stmt *stmt, unsigned depth, bool inExpression) {
    if (stmt)
      pending.push_back({Item::Kind::Visit, stmt, depth, inExpression});
  };
  // Children are pushed last first, so that they are visited in order.
  const auto visitChildren = [&](const Stmt &stmt, unsigned depth,
                                 bool inExpression) {
    const auto size = pending.size();
    for (const auto *child : stmt.children())
      visit(child, depth, inExpression);
    std::reverse(pending.begin() + size, pending.end());
  };
  visit(fn.getBody(), 0, false);
  while (!pending.empty()) {
    const auto item = pending.pop_back_val();
    if (item.kind == Item::Kind::Resume) {
      last = item.logical;
      continue;
    }
    if (item.kind == Item::Kind::Operator) {
      if (last != item.logical)
        ++points;
      last = item.logical;
      continue;
    }
    const auto &stmt = *item.stmt;
    const auto depth = item.depth;
    if (llvm::isa<Expr>(&stmt)) {
      // An expression written where a statement or a header goes starts a
      // complete expression.
      if (!item.inExpression) {
        pending.push_back({Item::Kind::Resume, nullptr, 0, false, last});
        last = Logical::None;
      }
      if (const auto op = logicalOf(stmt); op != Logical::None) {
        const auto &binary = llvm::cast<BinaryOperator>(stmt);
        visit(binary.getRHS(), depth, true);
        pending.push_back({Item::Kind::Operator, nullptr, 0, false, op});
        visit(binary.getLHS(), depth, true);
        continue;
      }
      if (const auto *inner = llvm::dyn_cast<StmtExpr>(&stmt)) {
        // ADR-019: the statements inside are a small body of the statement
        // that holds the expression, one level deeper.
        visit(inner->getSubStmt(), depth + 1, false);
        continue;
      }
      visitChildren(stmt, depth, true);
      continue;
    }
    if (const auto *s = llvm::dyn_cast<IfStmt>(&stmt)) {
      points += 1 + depth;
      // The pushes are last first: else, then, condition.
      if (const auto *other = s->getElse()) {
        if (llvm::isa<IfStmt>(other)) {
          // `else if` continues the chain at the chain's depth.
          visit(other, depth, false);
        } else {
          ++points;
          visit(other, depth + 1, false);
        }
      }
      visit(s->getThen(), depth + 1, false);
      visit(s->getCond(), depth, false);
      continue;
    }
    if (const auto *s = llvm::dyn_cast<ForStmt>(&stmt)) {
      points += 1 + depth;
      visit(s->getBody(), depth + 1, false);
      visit(s->getInc(), depth, false);
      visit(s->getCond(), depth, false);
      visit(s->getInit(), depth, false);
      continue;
    }
    if (const auto *s = llvm::dyn_cast<WhileStmt>(&stmt)) {
      points += 1 + depth;
      visit(s->getBody(), depth + 1, false);
      visit(s->getCond(), depth, false);
      continue;
    }
    if (const auto *s = llvm::dyn_cast<DoStmt>(&stmt)) {
      points += 1 + depth;
      visit(s->getCond(), depth, false);
      visit(s->getBody(), depth + 1, false);
      continue;
    }
    if (const auto *s = llvm::dyn_cast<SwitchStmt>(&stmt)) {
      points += 1 + depth;
      visit(s->getBody(), depth + 1, false);
      visit(s->getCond(), depth, false);
      continue;
    }
    if (llvm::isa<DeclStmt>(&stmt)) {
      // A declaration ends at its `;`: its initializers are one complete
      // expression.
      pending.push_back({Item::Kind::Resume, nullptr, 0, false, last});
      last = Logical::None;
      visitChildren(stmt, depth, true);
      continue;
    }
    visitChildren(stmt, depth, false);
  }
  return points;
}

} // namespace lcm
