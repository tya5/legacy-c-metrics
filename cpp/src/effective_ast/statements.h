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
// statement (also a computed goto). ADR-049: `variable` is called for every
// block-scope variable defined by a declaration statement (a `static` one
// too; not an `extern` declaration, a function, a typedef, a tag or an
// enumerator), once per declarator.
void walkStatements(const clang::FunctionDecl &fn,
                    llvm::function_ref<void(clang::SourceLocation)> statement,
                    llvm::function_ref<void(clang::SourceLocation)> operation,
                    llvm::function_ref<void(clang::SourceLocation)> continuation,
                    llvm::function_ref<void()> variable);

} // namespace lcm
#endif
