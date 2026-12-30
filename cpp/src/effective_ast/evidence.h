#ifndef LCM_EFFECTIVE_AST_EVIDENCE_H
#define LCM_EFFECTIVE_AST_EVIDENCE_H

#include "effective_ast/complexity.h"
#include "effective_ast/declarations.h"
#include "effective_ast/evaluation.h"
#include "effective_ast/records.h"

#include "clang/Basic/SourceLocation.h"

#include "llvm/ADT/STLFunctionalExtras.h"

#include <map>
#include <optional>
#include <utility>
#include <vector>

namespace clang {
class ASTContext;
class FunctionDecl;
class VarDecl;
} // namespace clang

namespace lcm {

// Matched conditional directive pairs in one file inclusion, as byte offsets.
using ConditionalRanges = std::vector<std::pair<unsigned, unsigned>>;
// The conditional groups of the analyzed files, per inclusion.
using FileConditions = std::map<clang::FileID, ConditionalRanges>;
// Is this inclusion one of an analyzed file?
using AnalyzedFile = llvm::function_ref<bool(clang::FileID)>;

// ADR-026: a macro definition of an analyzed file, as (the file's index
// among the translation unit's analyzed files, the definition's index in
// that file's S index).
using MacroKey = std::pair<unsigned, unsigned>;

// A function's points attributed to one macro definition (ADR-026
// MACRO_TRACE_COVERAGE): macro_replacement points spelled in its
// replacement list, and unresolved points whose innermost expansion is one
// of its expansions. ADR-030: the statements whose first token and the
// operator expressions whose operator token is spelled in its replacement
// list.
struct MacroPoints {
  int64_t resolved = 0;
  int64_t unresolved = 0;
  int64_t statements = 0;
  int64_t expressions = 0;
  // ADR-043: the return, break, continue and goto statements whose keyword
  // is spelled in its replacement list.
  int64_t continuations = 0;
};

// How points are attributed to the macro definitions of the analyzed files.
struct MacroAttribution {
  // The definition whose replacement list holds this spelling location.
  llvm::function_ref<std::optional<MacroKey>(clang::SourceLocation)> body;
  // The definition of the innermost expansion that produced this location.
  llvm::function_ref<std::optional<MacroKey>(clang::SourceLocation)> innermost;
};

struct FunctionEvidence {
  const clang::FunctionDecl *definition;
  EffectiveComplexity complexity;
  // ADR-030 STATEMENT_COUNT.
  int64_t statements;
  // ADR-043 CONTINUATION_COUNT.
  int64_t continuations;
  // ADR-061 EXIT_POINT_COUNT.
  int64_t exitPoints;
  // ADR-039 COGNITIVE_COMPLEXITY.
  int64_t cognitive;
  // ADR-041 NESTING_DEPTH.
  int64_t nesting;
  // ADR-044 STATE_MUTATION_COUNT, POINTER_DEREFERENCE_COUNT,
  // GLOBAL_ACCESS_COUNT.
  int64_t mutations;
  int64_t dereferences;
  int64_t globalAccesses;
  // ADR-049 LOCAL_VARIABLE_COUNT.
  int64_t locals;
  // ADR-064 BITWISE_EXPRESSION_COUNT.
  int64_t bitwise;
  // ADR-046 (see FunctionEvaluation).
  std::vector<const clang::FunctionDecl *> calls;
  // ADR-069 (see FunctionEvaluation).
  std::vector<DirectCall> named;
  int64_t indirectCalls;
  std::map<MacroKey, MacroPoints> macros;
  // ADR-055 (see FunctionEvaluation).
  SymbolReferences references;
  // ADR-065 (see FunctionEvaluation).
  std::vector<Access> accesses;
};

// ADR-055: the references of the initializer of a file-scope variable whose
// name is written in an analyzed file.
struct InitializerEvidence {
  const clang::VarDecl *variable;
  SymbolReferences references;
};

struct AstEvidence {
  // Definitions whose name is expanded in an analyzed file, in TU order.
  std::vector<FunctionEvidence> functions;
  // Outer expansion locations of points whose spelling origin is unresolved.
  std::vector<clang::SourceLocation> unresolved;
  // ADR-051, ADR-085: the file-scope variable definitions whose
  // name is written in an analyzed file, one per variable (a tentative
  // definition stands for its variable only where no definition follows), in
  // TU order.
  std::vector<const clang::VarDecl *> variables;
  // ADR-055: in TU order.
  std::vector<InitializerEvidence> initializers;
  // ADR-059: the struct/union definitions of the declarations written in an
  // analyzed file, in TU order.
  std::vector<RecordEvidence> records;
  // ADR-107: the enum definitions of those declarations, in TU order.
  std::vector<EnumEvidence> enums;
  // ADR-064: the integer declarations written in an analyzed file, in TU
  // order.
  std::vector<IntegerDeclaration> integerDeclarations;
  // ADR-105: the external-linkage variable declarations that are no
  // definition, in those same declarations.
  std::vector<const clang::VarDecl *> externs;
};

// ADR-051: the declaration that is the variable's definition in this
// translation unit: its definition or, where it has only tentative
// definitions, the first of them. Null for a variable with no definition.
const clang::VarDecl *variableDefinition(const clang::VarDecl &var,
                                         clang::ASTContext &ctx);

AstEvidence collectAstEvidence(clang::ASTContext &ctx, AnalyzedFile analyzed,
                               FileConditions conditions,
                               const MacroAttribution &attribution,
                               const RegisterPatterns &registers,
                               EntityAt entityAt);

} // namespace lcm
#endif
