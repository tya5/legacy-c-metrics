#include "effective_ast/statements.h"

#include "clang/AST/Decl.h"
#include "clang/AST/Expr.h"
#include "clang/AST/Stmt.h"
#include "llvm/ADT/SmallVector.h"

#include <optional>
#include <utility>

namespace lcm {
namespace {

using namespace clang;

// ADR-030: a statement other than an expression statement is counted unless
// it only groups or labels others (or is empty).
bool countedNonExpression(const Stmt &stmt) {
  return !llvm::isa<CompoundStmt, NullStmt, LabelStmt, CaseStmt, DefaultStmt,
                    AttributedStmt>(&stmt);
}

// Is `child` of `parent` written where a statement goes: directly in a
// compound statement, or the body of a control statement or label?
bool statementPosition(const Stmt &parent, const Stmt *child) {
  if (llvm::isa<CompoundStmt>(&parent))
    return true;
  if (const auto *s = llvm::dyn_cast<IfStmt>(&parent))
    return child == s->getThen() || child == s->getElse();
  if (const auto *s = llvm::dyn_cast<WhileStmt>(&parent))
    return child == s->getBody();
  if (const auto *s = llvm::dyn_cast<DoStmt>(&parent))
    return child == s->getBody();
  if (const auto *s = llvm::dyn_cast<ForStmt>(&parent))
    return child == s->getBody();
  if (const auto *s = llvm::dyn_cast<SwitchStmt>(&parent))
    return child == s->getBody();
  if (const auto *s = llvm::dyn_cast<SwitchCase>(&parent))
    return child == s->getSubStmt();
  if (const auto *s = llvm::dyn_cast<LabelStmt>(&parent))
    return child == s->getSubStmt();
  if (const auto *s = llvm::dyn_cast<AttributedStmt>(&parent))
    return child == s->getSubStmt();
  return false;
}

// ADR-043: the keyword of a statement that moves control out of its place.
std::optional<SourceLocation> continuationKeyword(const Stmt &stmt) {
  if (const auto *s = llvm::dyn_cast<ReturnStmt>(&stmt))
    return s->getReturnLoc();
  if (const auto *s = llvm::dyn_cast<BreakStmt>(&stmt))
    return s->getBreakLoc();
  if (const auto *s = llvm::dyn_cast<ContinueStmt>(&stmt))
    return s->getContinueLoc();
  if (const auto *s = llvm::dyn_cast<GotoStmt>(&stmt))
    return s->getGotoLoc();
  if (const auto *s = llvm::dyn_cast<IndirectGotoStmt>(&stmt))
    return s->getGotoLoc();
  return std::nullopt;
}

// ADR-049: does the declaration define a variable of a block scope?
bool localVariableDefinition(const Decl &decl) {
  const auto *variable = llvm::dyn_cast<VarDecl>(&decl);
  return variable && variable->isLocalVarDecl() &&
         !variable->hasExternalStorage();
}

// ADR-030: the token that stands for an operator expression.
std::optional<SourceLocation> operatorToken(const Stmt &stmt) {
  if (const auto *e = llvm::dyn_cast<UnaryOperator>(&stmt))
    return e->getOperatorLoc();
  if (const auto *e = llvm::dyn_cast<BinaryOperator>(&stmt))
    return e->getOperatorLoc();
  if (const auto *e = llvm::dyn_cast<AbstractConditionalOperator>(&stmt))
    return e->getQuestionLoc();
  if (const auto *e = llvm::dyn_cast<CallExpr>(&stmt))
    return e->getRParenLoc();
  if (const auto *e = llvm::dyn_cast<ArraySubscriptExpr>(&stmt))
    return e->getRBracketLoc();
  if (const auto *e = llvm::dyn_cast<MemberExpr>(&stmt)) {
    // Clang reaches a member of an anonymous struct or union through an
    // implicit access of the anonymous member, which has no token of its own.
    const auto *field = llvm::dyn_cast<FieldDecl>(e->getMemberDecl());
    if (field && field->isAnonymousStructOrUnion())
      return std::nullopt;
    return e->getOperatorLoc();
  }
  if (const auto *e = llvm::dyn_cast<CStyleCastExpr>(&stmt))
    return e->getLParenLoc();
  if (const auto *e = llvm::dyn_cast<UnaryExprOrTypeTraitExpr>(&stmt)) {
    const auto kind = e->getKind();
    if (kind == UETT_SizeOf || kind == UETT_AlignOf ||
        kind == UETT_PreferredAlignOf)
      return e->getOperatorLoc();
  }
  return std::nullopt;
}

} // namespace

void walkStatements(const FunctionDecl &fn,
                    llvm::function_ref<void(SourceLocation)> statement,
                    llvm::function_ref<void(SourceLocation)> operation,
                    llvm::function_ref<void(SourceLocation)> continuation,
                    llvm::function_ref<void()> variable) {
  // (node, written where a statement goes)
  llvm::SmallVector<std::pair<const Stmt *, bool>, 32> pending{
      {fn.getBody(), true}};
  while (!pending.empty()) {
    const auto [stmt, position] = pending.pop_back_val();
    if (!stmt)
      continue;
    if (llvm::isa<Expr>(stmt) ? position : countedNonExpression(*stmt))
      statement(stmt->getBeginLoc());
    if (const auto token = operatorToken(*stmt))
      operation(*token);
    if (const auto keyword = continuationKeyword(*stmt))
      continuation(*keyword);
    if (const auto *declarations = llvm::dyn_cast<DeclStmt>(stmt))
      for (const auto *decl : declarations->decls())
        if (localVariableDefinition(*decl))
          variable();
    for (const auto *child : stmt->children())
      pending.push_back({child, statementPosition(*stmt, child)});
  }
}

} // namespace lcm
