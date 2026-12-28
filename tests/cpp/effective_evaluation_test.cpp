#include "effective_ast/evaluation.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Frontend/ASTUnit.h"
#include "clang/Tooling/Tooling.h"
#include "llvm/Support/raw_ostream.h"

#include <map>
#include <string>
#include <vector>

namespace {

using Reason = lcm::EvaluationUncertainty;
using llvm::StringRef;

struct Point {
  StringRef kind;
  unsigned line;
  unsigned column;

  bool operator==(const Point &other) const {
    return kind == other.kind && line == other.line && column == other.column;
  }
};

struct Expected {
  StringRef function;
  std::vector<Point> points;
  std::vector<Reason> issues;
};

bool check(StringRef code, const std::vector<Expected> &expected) {
  const auto ast = clang::tooling::buildASTFromCodeWithArgs(
      code, {"-std=gnu17", "-target", "x86_64-unknown-linux-gnu"},
      "evaluation.c");
  if (!ast || ast->getDiagnostics().hasErrorOccurred())
    return false;

  auto &ctx = ast->getASTContext();
  const auto &sm = ctx.getSourceManager();
  std::map<std::string, const clang::FunctionDecl *> definitions;
  for (const auto *decl : ctx.getTranslationUnitDecl()->decls())
    if (const auto *fn = llvm::dyn_cast<clang::FunctionDecl>(decl))
      if (fn->doesThisDeclarationHaveABody())
        definitions.emplace(fn->getNameAsString(), fn);
  if (definitions.size() != expected.size()) {
    llvm::errs() << "Unexpected number of function definitions\n";
    return false;
  }

  bool ok = true;
  for (const auto &e : expected) {
    const auto entry = definitions.find(e.function.str());
    if (entry == definitions.end()) {
      llvm::errs() << "Missing definition " << e.function << '\n';
      ok = false;
      continue;
    }
    const auto actual =
        lcm::evaluateFunction(*entry->second, lcm::RegisterPatterns{});
    std::vector<Point> points;
    for (auto point : actual.points) {
      const auto at = sm.getSpellingLoc(point.location);
      points.push_back({point.kind, sm.getSpellingLineNumber(at),
                        sm.getSpellingColumnNumber(at)});
    }
    std::vector<Reason> issues;
    for (auto issue : actual.issues) {
      issues.push_back(issue.reason);
      if (!sm.isWrittenInMainFile(issue.location) ||
          issue.location.isMacroID()) {
        llvm::errs() << e.function << ": missing physical issue location\n";
        ok = false;
      }
    }
    if (points != e.points || issues != e.issues ||
        actual.covered() != e.issues.empty()) {
      ok = false;
      llvm::errs() << e.function << ": unexpected points or coverage\n";
      for (auto point : points)
        llvm::errs() << "  " << point.kind << ' ' << point.line << ':'
                     << point.column << '\n';
      for (auto issue : actual.issues)
        llvm::errs() << "  issue " << static_cast<unsigned>(issue.reason) << ' '
                     << sm.getSpellingLineNumber(issue.location) << ':'
                     << sm.getSpellingColumnNumber(issue.location) << '\n';
    }
  }
  return ok;
}

bool definitionBounds() {
  // The prototype, fixed outer dimension and nested prototype contribute no
  // points. The bound of each actual parameter is visited before the body.
  return check(R"(int a(int n, int x[n ? 5 : 6][n ? 7 : 8]);
int a(int n, int x[(1 ? 2 : 3)][n ? 4 : 5]) { return 0; }
int b(int n, int x[n ? 4 : 5]) { return 0; }
int c(int n, int (*x)[n ? 4 : 5]) { return 0; }
int d(int n, void (*p)(int x[n ? 4 : 5])) { return 0; }
#define BOUND(n) ((n) ? 2 : 3)
int macro(int n, int x[BOUND(n)]) { return 0; }
)",
               {{"a", {{"base", 2, 5}, {"conditional", 2, 35}}, {}},
                {"b", {{"base", 3, 5}, {"conditional", 3, 22}}, {}},
                {"c", {{"base", 4, 5}, {"conditional", 4, 25}}, {}},
                {"d", {{"base", 5, 5}}, {}},
                {"macro", {{"base", 7, 5}, {"conditional", 6, 23}}, {}}});
}

bool expressionContexts() {
  return check(R"(int needed(int n) { return sizeof(int[n ? 2 : 3]); }
int fixed(int n) { return sizeof(n ? 2 : 3); }
int vlaexpr(int n, int (*p)[n]) { return sizeof(*(n ? p : p)); }
int align(int n) { return _Alignof(int[n ? 2 : 3]); }
int generic(int n) { return _Generic(n ? 2 : 3, int: n && 1, default: n || 0); }
int alias(int n) { typedef int A[n ? 2 : 3]; return sizeof(A); }
int mixed(int n) { return sizeof(int[1 ? 2 : 3][n ? 4 : 5]); }
int ordinary(int n) { if (0) return (int)(n ? 2 : 3); return 0 && (n || 0); }
int constants(int n) {
  static int a = 1 ? 2 : 3;
  int b = 1 ? 2 : 3;
  switch (n) { case 1 ? 2 : 3: if (a) return b; }
  return 0;
}
)",
               {{"needed", {{"base", 1, 5}, {"conditional", 1, 41}}, {}},
                {"fixed", {{"base", 2, 5}}, {}},
                {"vlaexpr", {{"base", 3, 5}, {"conditional", 3, 53}}, {}},
                {"align", {{"base", 4, 5}}, {}},
                {"generic", {{"base", 5, 5}, {"logical_and", 5, 56}}, {}},
                {"alias", {{"base", 6, 5}, {"conditional", 6, 36}}, {}},
                {"mixed", {{"base", 7, 5}, {"conditional", 7, 51}}, {}},
                {"ordinary",
                 {{"base", 8, 5},
                  {"if", 8, 23},
                  {"conditional", 8, 45},
                  {"logical_and", 8, 64},
                  {"logical_or", 8, 70}},
                 {}},
                {"constants",
                 {{"base", 9, 5},
                  {"conditional", 11, 13},
                  {"case", 12, 16},
                  {"if", 12, 32}},
                 {}}});
}

bool fallbackCoverage() {
  return check(R"(int optional(int n) { return sizeof(int (*)[n ? 2 : 3]); }
int mixed(int n, int m) { return sizeof(int (*[n ? 2 : 3])[m ? 4 : 5]); }
int optexpr(int n, void *p) { return sizeof((int (*)[n ? 2 : 3])p); }
int vmcast(int n, void *p) { return (int (*)[n ? 2 : 3])(n ? p : p) != 0; }
int unevaluated(int n, void *p) { return _Generic(n, int: 0, default: (int (*)[n ? 2 : 3])p != 0); }
int safe_size(int n) { return sizeof(__builtin_choose_expr(1, n ? 2 : 3, 0)); }
int typ(int n) { __typeof__(n ? 2 : 3) x = 0; return x; }
int choose(int n) { return __builtin_choose_expr(1, n ? 2 : 3, 0); }
int neighbor(int n) { if (n) return 1; return 0; }
)",
               {{"optional", {{"base", 1, 5}}, {Reason::OptionalSizeofBound}},
                {"mixed",
                 {{"base", 2, 5}, {"conditional", 2, 50}},
                 {Reason::OptionalSizeofBound}},
                {"optexpr", {{"base", 3, 5}}, {Reason::OptionalSizeofBound}},
                {"vmcast",
                 {{"base", 4, 5}, {"conditional", 4, 60}},
                 {Reason::VariablyModifiedCast}},
                {"unevaluated", {{"base", 5, 5}}, {}},
                {"safe_size", {{"base", 6, 5}}, {}},
                {"typ", {{"base", 7, 5}}, {Reason::UnsupportedType}},
                {"choose",
                 {{"base", 8, 5}, {"conditional", 8, 55}},
                 {Reason::UnsupportedExpression}},
                {"neighbor", {{"base", 9, 5}, {"if", 9, 23}}, {}}});
}

bool selectionAndUnevaluatedLeaves() {
  // A GNU selection can remain unsupported for exactness while Clang's
  // selected alternative is the only subtree eligible to contribute points.
  return check(
      R"(int unchosen(int n) { return __builtin_choose_expr(1 ? 1 : 0, 0, n ? 2 : 3); }
int selected(int n) { return __builtin_choose_expr(0 ? 1 : 0, n || 1, n && 0); }
int address(void) { return sizeof(&&done); done: return 0; }
int outer_addr(int n) {
  return sizeof(((int (*)[n ? 2 : 3])&&done, &&done));
  done: return 0;
}
)",
      {{"unchosen", {{"base", 1, 5}}, {Reason::UnsupportedExpression}},
       {"selected",
        {{"base", 2, 5}, {"logical_and", 2, 73}},
        {Reason::UnsupportedExpression}},
       {"address", {{"base", 3, 5}}, {}},
       {"outer_addr", {{"base", 4, 5}}, {Reason::OptionalSizeofBound}}});
}

} // namespace

int main() {
  const bool definitions = definitionBounds();
  const bool expressions = expressionContexts();
  const bool fallback = fallbackCoverage();
  const bool selection = selectionAndUnevaluatedLeaves();
  return definitions && expressions && fallback && selection ? 0 : 1;
}
