#include "effective_ast/evidence.h"
#include "preprocessor/profile_location.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/AST/Expr.h"
#include "clang/AST/Stmt.h"
#include "clang/AST/TypeLoc.h"
#include "clang/Basic/SourceManager.h"
#include "llvm/ADT/DenseSet.h"
#include "llvm/ADT/SmallVector.h"

#include <algorithm>
#include <iterator>

namespace lcm {
namespace {

using namespace clang;
using llvm::json::Array;
using llvm::json::Object;

// Compact matched, potentially nested choices before looking up point
// locations.
ConditionalRanges outerRanges(ConditionalRanges ranges) {
  std::sort(ranges.begin(), ranges.end());
  ConditionalRanges outer;
  for (const auto &range : ranges) {
    if (!outer.empty() && range.first <= outer.back().second)
      outer.back().second = std::max(outer.back().second, range.second);
    else
      outer.push_back(range);
  }
  return outer;
}

class Points {
public:
  Points(const SourceManager &sm, const ConditionalRanges &conditions,
         Array &diagnostics)
      : sm(sm), conditions(conditions), diagnostics(diagnostics) {}

  Object location(llvm::StringRef kind, SourceLocation loc) {
    const auto expansion = sm.getExpansionLoc(loc);
    bool bodySpelling = false;
    for (auto spelling = loc; spelling.isMacroID();
         spelling = sm.getImmediateSpellingLoc(spelling))
      bodySpelling |= sm.isMacroBodyExpansion(spelling);
    const auto spellingLoc = sm.getSpellingLoc(loc);
    auto spelling = profilePoint(sm, spellingLoc);
    const auto spellingKind = spelling.getString("kind");
    const char *origin = "unresolved";
    if (spellingKind == llvm::StringRef("file"))
      origin = bodySpelling ? "macro_replacement" : "source_file";
    else if (spellingKind == llvm::StringRef("builtin") ||
             spellingKind == llvm::StringRef("command_line") ||
             (loc.isMacroID() && spellingLoc.isValid() &&
              sm.getBufferName(spellingLoc) == "<scratch space>"))
      origin = "builtin_or_generated";

    if (llvm::StringRef(origin) == "unresolved")
      diagnostics.push_back(
          Object{{"code", "unresolved_origin"},
                 {"message",
                  "Clang did not establish the spelling origin of this point"},
                 {"location", profilePoint(sm, expansion)}});

    Array frames;
    // Follow expansion ancestry, not event order. For an argument expansion,
    // its expansion start is the parameter use in the enclosing expansion.
    for (auto frame = loc; frame.isMacroID();) {
      const auto caller = sm.getImmediateExpansionRange(frame).getBegin();
      frames.push_back(Object{
          {"kind", sm.isMacroArgExpansion(frame) ? "argument" : "replacement"},
          {"spelling", profilePoint(sm, sm.getSpellingLoc(frame))},
          {"caller_spelling", profilePoint(sm, sm.getSpellingLoc(caller))},
          {"expansion", profilePoint(sm, sm.getExpansionLoc(caller))}});
      frame = caller;
    }
    return Object{{"kind", kind},
                  {"origin", origin},
                  {"activation", activation(expansion)},
                  {"spelling", std::move(spelling)},
                  {"expansion", profilePoint(sm, expansion)},
                  {"frames", std::move(frames)}};
  }

private:
  const char *activation(SourceLocation loc) const {
    if (loc.isInvalid() || !sm.isWrittenInMainFile(loc))
      return "condition_unknown";
    const unsigned offset = sm.getFileOffset(loc);
    const auto next = std::upper_bound(
        conditions.begin(), conditions.end(), offset,
        [](unsigned value, const auto &range) { return value < range.first; });
    return next != conditions.begin() && offset < std::prev(next)->second
               ? "selected_conditional_arm"
               : "unconditional";
  }

  const SourceManager &sm;
  const ConditionalRanges &conditions;
  Array &diagnostics;
};

void collectPoint(const Stmt &stmt, Points &evidence, Array &points) {
  const auto emit = [&](llvm::StringRef kind, SourceLocation at) {
    points.push_back(evidence.location(kind, at));
  };
  if (const auto *s = llvm::dyn_cast<IfStmt>(&stmt))
    emit("if", s->getIfLoc());
  else if (const auto *s = llvm::dyn_cast<ForStmt>(&stmt))
    emit("for", s->getForLoc());
  else if (const auto *s = llvm::dyn_cast<WhileStmt>(&stmt))
    emit("while", s->getWhileLoc());
  else if (const auto *s = llvm::dyn_cast<DoStmt>(&stmt))
    emit("do", s->getDoLoc());
  else if (const auto *s = llvm::dyn_cast<CaseStmt>(&stmt))
    emit("case", s->getCaseLoc());
  else if (const auto *s = llvm::dyn_cast<DefaultStmt>(&stmt))
    emit("default", s->getDefaultLoc());
  else if (const auto *s = llvm::dyn_cast<AbstractConditionalOperator>(&stmt))
    emit("conditional", s->getQuestionLoc());
  else if (const auto *s = llvm::dyn_cast<BinaryOperator>(&stmt)) {
    if (s->getOpcode() == BO_LAnd)
      emit("logical_and", s->getOperatorLoc());
    else if (s->getOpcode() == BO_LOr)
      emit("logical_or", s->getOperatorLoc());
  }
}

// DeclStmt's default child iterator mixes variable-array sizes with variable
// initializers. A VariableArrayType can even wrap a fixed dimension when its
// elements have variable size. Use one written-type path for both direct and
// pointer-nested arrays, testing each dimension separately; keep initializers
// as normal expression children, not subject to the bound-only filter.
void appendDeclarationChildren(const DeclStmt &stmt, const ASTContext &ctx,
                               llvm::SmallVectorImpl<const Stmt *> &remaining) {
  for (const auto *decl : stmt.decls()) {
    const auto *var = llvm::dyn_cast<VarDecl>(decl);
    const TypeSourceInfo *source = var ? var->getTypeSourceInfo() : nullptr;
    if (const auto *alias = llvm::dyn_cast<TypedefDecl>(decl))
      source = alias->getTypeSourceInfo();
    if (source) {
      for (auto loc = source->getTypeLoc(); loc; loc = loc.getNextTypeLoc()) {
        const auto array = loc.getAs<VariableArrayTypeLoc>();
        if (!array || array.getLBracketLoc().isInvalid())
          continue;
        const auto *size = array.getSizeExpr();
        if (size && !size->isIntegerConstantExpr(ctx))
          remaining.push_back(size);
      }
    }
    if (var && var->getInit())
      remaining.push_back(var->getInit());
  }
}

} // namespace

Array collectAstEvidence(ASTContext &ctx, ConditionalRanges conditions,
                         Array &diagnostics) {
  const auto &sm = ctx.getSourceManager();
  conditions = outerRanges(std::move(conditions));
  Points evidence(sm, conditions, diagnostics);
  Array functions;
  for (const auto *decl : ctx.getTranslationUnitDecl()->decls()) {
    const auto *fn = llvm::dyn_cast<FunctionDecl>(decl);
    if (!fn || !fn->doesThisDeclarationHaveABody())
      continue;
    const auto at = sm.getExpansionLoc(fn->getLocation());
    if (at.isInvalid() || !sm.isWrittenInMainFile(at))
      continue;
    Array points;
    points.push_back(evidence.location("base", fn->getLocation()));
    llvm::SmallVector<const Stmt *, 32> remaining{fn->getBody()};
    llvm::DenseSet<const Stmt *> visited;
    while (!remaining.empty()) {
      const auto *stmt = remaining.pop_back_val();
      if (!stmt || !visited.insert(stmt).second)
        continue;
      // The same node can be shared e.g. by GNU's omitted-middle conditional.
      // Separate AST nodes from separate expansions are never deduplicated by
      // spelling.
      collectPoint(*stmt, evidence, points);
      const auto firstChild = remaining.size();
      if (const auto *declarations = llvm::dyn_cast<DeclStmt>(stmt))
        appendDeclarationChildren(*declarations, ctx, remaining);
      else
        for (const auto *child : stmt->children())
          remaining.push_back(child);
      std::reverse(remaining.begin() + firstChild, remaining.end());
    }
    functions.push_back(Object{{"name", fn->getNameAsString()},
                               {"name_location", profilePoint(sm, at)},
                               {"points", std::move(points)}});
  }
  return functions;
}

} // namespace lcm
