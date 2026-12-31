#ifndef LCM_EFFECTIVE_AST_EVALUATION_H
#define LCM_EFFECTIVE_AST_EVALUATION_H

#include "clang/Basic/SourceLocation.h"
#include "llvm/ADT/SmallVector.h"
#include "llvm/ADT/StringRef.h"

#include <optional>
#include <string>
#include <string_view>
#include <tuple>
#include <vector>

namespace clang {
class Expr;
class FunctionDecl;
class Stmt;
class ValueDecl;
class VarDecl;
} // namespace clang

namespace lcm {

struct EvaluatedPoint {
  llvm::StringRef kind;
  clang::SourceLocation
      location; // Keep macro ancestry for origin classification.
};

enum class EvaluationUncertainty {
  OptionalSizeofBound,
  VariablyModifiedCast,
  UnsupportedType,
  UnsupportedExpression,
  UnsupportedDeclaration,
};

// ADR-085: how code uses a file-scope variable it names: reads its value,
// writes it, both, or takes its address (that of an array when it becomes a
// pointer), as a pointer to a const-qualified type or as any other value.
enum class VariableUse { Read, Write, ReadWrite, AddressConst, Address };

struct VariableReference {
  const clang::VarDecl *variable;
  VariableUse use;
  clang::SourceLocation at; // ADR-109: of the name, macro ancestry kept.
};

// The file-scope functions and variables (local `static` excluded) some code
// names, in walk order.
struct SymbolReferences {
  // ADR-055: the functions named other than as the callee of a direct call,
  // Clang's `__builtin_` functions left out.
  std::vector<const clang::FunctionDecl *> addresses;
  // ADR-085.
  std::vector<VariableReference> variables;
};

// ADR-065: what an access does with the object of its target: reads its
// value (an lvalue-to-rvalue conversion), writes it (the left operand of `=`)
// or both (the left operand of a compound assignment, the operand of `++` or
// `--`).
enum class AccessKind { Read, Write, ReadWrite };

// ADR-071: the registrations of `[embedded]` (patterns of identifier
// characters and `*`, matched against whole names), each sorted and distinct.
struct RegisterPatterns {
  std::vector<std::string> types;
  std::vector<std::string> variables;
};

// ADR-071: why an access is a register access, in order of precedence: its
// walk (ADR-065) reaches an integer constant expression, passes an object
// whose type has a name `register_types` matches, or ends at a variable
// `register_variables` matches.
enum class RegisterRule { Address, Type, Variable };

struct RegisterMatch {
  RegisterRule rule;
  // The first matching pattern in name order; none for `Address`.
  std::optional<std::string> pattern;
  bool operator<(const RegisterMatch &other) const {
    return std::tie(rule, pattern) < std::tie(other.rule, other.pattern);
  }
  bool operator==(const RegisterMatch &other) const {
    return std::tie(rule, pattern) == std::tie(other.rule, other.pattern);
  }
};

// ADR-065: an access whose target has a volatile-qualified type or is a
// register (ADR-071).
struct Access {
  const clang::Expr *target;
  AccessKind kind;
  bool isVolatile;
  std::optional<RegisterMatch> registerMatch;
};

struct EvaluationIssue {
  EvaluationUncertainty reason;
  clang::SourceLocation
      location; // Physical outer expansion, not presumed location.
};

// ADR-069: a call whose callee is a function declaration, and where it begins.
struct DirectCall {
  const clang::FunctionDecl *callee;
  clang::SourceLocation at;
};

struct FunctionEvaluation {
  static constexpr std::string_view formula = "LCM-BC-v1";
  std::vector<EvaluatedPoint> points;
  std::vector<EvaluationIssue> issues;
  // ADR-041 NESTING_DEPTH: the deepest if/switch/while/do/for, counting the
  // control statements around it in the evaluated AST (one directly in the
  // body, an `else if` at the depth of its `if`); 0 without one.
  int64_t nesting = 0;
  // ADR-044, over the evaluated expressions: STATE_MUTATION_COUNT (`=`,
  // compound assignments, prefix and postfix `++`/`--`),
  // POINTER_DEREFERENCE_COUNT (unary `*` on an object pointer, `->`, a
  // subscript of a pointer value) and GLOBAL_ACCESS_COUNT (references to
  // variables of file scope, `extern` ones included, local `static` excluded).
  int64_t mutations = 0;
  int64_t dereferences = 0;
  int64_t globalAccesses = 0;
  // ADR-064 BITWISE_EXPRESSION_COUNT: binary `&` `|` `^` `<<` `>>`, their
  // compound assignments and unary `~`.
  int64_t bitwise = 0;
  // ADR-046: the callee of each evaluated call that names a function (`f(x)`,
  // `(*f)(x)`), in walk order, Clang's `__builtin_` functions left out; and
  // the calls whose callee is no function declaration (through a pointer).
  std::vector<const clang::FunctionDecl *> calls;
  // ADR-069: every direct call, Clang's `__builtin_` functions included
  // (`_FORTIFY_SOURCE` headers turn `memcpy` into `__builtin___memcpy_chk`),
  // with where it begins (macro ancestry kept).
  std::vector<DirectCall> named;
  int64_t indirectCalls = 0;
  // ADR-055: also those in the initializers of local `static` variables,
  // which the evaluated tree does not walk.
  SymbolReferences references;
  // ADR-065: the volatile and register accesses of the evaluated tree, in
  // walk order.
  std::vector<Access> accesses;
  bool covered() const { return issues.empty(); }
};

// Internal only. Coverage describes evaluation-context handling, not spelling
// origin, Clang/PP status, or public availability. Requires a valid definition.
FunctionEvaluation evaluateFunction(const clang::FunctionDecl &fn,
                                    const RegisterPatterns &registers);

// ADR-090: appends the statements and expressions `stmt`, a part of `fn`,
// evaluates. The one decision of what is evaluated.
void evaluatedChildren(const clang::FunctionDecl &fn, const clang::Stmt &stmt,
                       llvm::SmallVectorImpl<const clang::Stmt *> &out);

// ADR-068, ADR-071: does the whole of `name` match `pattern`, whose `*` matches
// any run of characters (also none)?
bool matchesPattern(std::string_view pattern, std::string_view name);

// ADR-055: the references of a file-scope variable's initializer, walked as
// an evaluated expression (unevaluated operands left out).
SymbolReferences initializerReferences(const clang::VarDecl &var);

} // namespace lcm
#endif
