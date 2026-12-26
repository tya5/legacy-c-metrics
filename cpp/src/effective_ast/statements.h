#ifndef LCM_EFFECTIVE_AST_STATEMENTS_H
#define LCM_EFFECTIVE_AST_STATEMENTS_H

#include "clang/Basic/SourceLocation.h"

#include "llvm/ADT/STLFunctionalExtras.h"

namespace clang {
class FunctionDecl;
}

namespace lcm {

// ADR-030: every statement counted for STATEMENT_COUNT in the function body
// (`statement` gets its first token) and every operator expression
// (`operation` gets its operator token), written anywhere in the body. ADR-043:
// `continuation` gets the keyword of every return, break, continue and goto
// statement (also a computed goto).
void walkStatements(const clang::FunctionDecl &fn,
                    llvm::function_ref<void(clang::SourceLocation)> statement,
                    llvm::function_ref<void(clang::SourceLocation)> operation,
                    llvm::function_ref<void(clang::SourceLocation)> continuation);

} // namespace lcm
#endif
