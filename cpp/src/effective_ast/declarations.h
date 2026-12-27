#ifndef LCM_EFFECTIVE_AST_DECLARATIONS_H
#define LCM_EFFECTIVE_AST_DECLARATIONS_H

#include "clang/Basic/SourceLocation.h"

#include <vector>

namespace clang {
class ASTContext;
class Decl;
} // namespace clang

namespace lcm {

// ADR-064: one declaration of an integer type: where it is written (the
// expansion location of its name) and whether the typedef chain of its
// written type has one of the eight fixed-width names.
struct IntegerDeclaration {
  clang::SourceLocation at;
  bool fixedWidth;
};

// The declarations in `decl`, its nested declarations and the bodies of its
// functions: variables (file scope, block scope, `extern`), the parameters of
// function declarations and definitions, and the members of structs and
// unions, in traversal order. An array stands for its element type; a type
// whose canonical form is not a built-in integer type other than `_Bool` (a
// pointer, an enum, a record) is left out.
void collectIntegerDeclarations(clang::ASTContext &ctx, clang::Decl &decl,
                                std::vector<IntegerDeclaration> &out);

} // namespace lcm

#endif
