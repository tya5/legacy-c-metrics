#ifndef LCM_PROFILE_COMPILED_TEXT_H
#define LCM_PROFILE_COMPILED_TEXT_H

#include "clang/AST/Decl.h"
#include "clang/Lex/MacroInfo.h"
#include "clang/Lex/Preprocessor.h"
#include "llvm/ADT/ArrayRef.h"
#include "llvm/ADT/DenseMap.h"

#include <cstddef>
#include <string>
#include <vector>

namespace lcm {

// ADR-119: the tokens the preprocessor gave the parser, in order, and the
// fingerprints of the definitions in them. A token of `__LINE__` and of the
// other builtin macros whose value depends on the place or the time counts by
// the macro's name.
class CompiledText {
public:
  explicit CompiledText(const clang::Preprocessor &pp) : pp(pp) {}

  void token(const clang::Token &token) { tokens.push_back(token); }
  // An expansion of a macro, before its tokens are given.
  void expanded(const clang::Token &name, const clang::MacroInfo &macro);

  // From the first token of its declaration to the end of its body.
  std::vector<std::string>
  functions(llvm::ArrayRef<const clang::FunctionDecl *> definitions) const;
  // The whole declaration that defines it, to its `;`.
  std::vector<std::string>
  variables(llvm::ArrayRef<const clang::VarDecl *> definitions) const;

private:
  // The index of the tokens at `locations`, where a token is there.
  using Places = llvm::DenseMap<clang::SourceLocation, std::size_t>;
  Places places(llvm::ArrayRef<const clang::DeclaratorDecl *> definitions,
                llvm::ArrayRef<clang::SourceLocation> ends) const;
  std::size_t start(const Places &at,
                    const clang::DeclaratorDecl &definition) const;
  const clang::IdentifierInfo *builtinOf(clang::SourceLocation at) const;
  std::string fingerprint(std::size_t begin, std::size_t end) const;

  const clang::Preprocessor &pp;
  std::vector<clang::Token> tokens;
  // The builtin macros' names, by where an expansion of one is.
  llvm::DenseMap<clang::SourceLocation, const clang::IdentifierInfo *> builtins;
};

} // namespace lcm

#endif
