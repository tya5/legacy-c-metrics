#include "profile/compiled_text.h"

#include "source_index/token_digest.h"

#include "clang/AST/Stmt.h"
#include "clang/Basic/SourceManager.h"
#include "llvm/ADT/STLExtras.h"
#include "llvm/ADT/SmallString.h"
#include "llvm/ADT/StringSwitch.h"

#include <algorithm>
#include <stdexcept>

namespace lcm {

using namespace clang;

void CompiledText::expanded(const Token &name, const MacroInfo &macro) {
  const auto *identifier = name.getIdentifierInfo();
  if (macro.isBuiltinMacro() &&
      llvm::StringSwitch<bool>(identifier->getName())
          .Cases("__LINE__", "__COUNTER__", "__DATE__", "__TIME__", true)
          .Cases("__TIMESTAMP__", "__FILE__", "__BASE_FILE__", "__FILE_NAME__",
                 true)
          .Default(false))
    builtins.try_emplace(name.getLocation(), identifier);
}

const IdentifierInfo *CompiledText::builtinOf(SourceLocation at) const {
  const auto &sm = pp.getSourceManager();
  // A macro's argument keeps the location it was given at.
  while (sm.isMacroArgExpansion(at))
    at = sm.getImmediateSpellingLoc(at);
  if (!at.isMacroID())
    return nullptr;
  return builtins.lookup(sm.getImmediateExpansionRange(at).getBegin());
}

std::string CompiledText::fingerprint(std::size_t begin,
                                      std::size_t end) const {
  TokenDigest digest;
  llvm::SmallString<64> buffer;
  for (const auto &token :
       llvm::ArrayRef(tokens).slice(begin, end - begin)) {
    if (token.isAnnotation()) {
      digest.token(token.getKind(), {});
      continue;
    }
    if (const auto *builtin =
            builtins.empty() ? nullptr : builtinOf(token.getLocation())) {
      digest.builtin(builtin->getName());
      continue;
    }
    buffer.clear();
    digest.token(token.getKind(), pp.getSpelling(token, buffer));
  }
  return digest.finish();
}

CompiledText::Places
CompiledText::places(llvm::ArrayRef<const DeclaratorDecl *> definitions,
                     llvm::ArrayRef<SourceLocation> ends) const {
  constexpr auto kNone = static_cast<std::size_t>(-1);
  Places at;
  for (const auto *definition : definitions) {
    at.try_emplace(definition->getBeginLoc(), kNone);
    at.try_emplace(definition->getLocation(), kNone);
  }
  for (const auto end : ends)
    at.try_emplace(end, kNone);
  if (at.empty())
    return at;
  for (std::size_t i = 0; i < tokens.size(); ++i)
    if (const auto found = at.find(tokens[i].getLocation());
        found != at.end() && found->second == kNone)
      found->second = i;
  return at;
}

// The declaration starts after the previous one; Clang's first location
// leaves out what is before the type, such as an attribute.
std::size_t CompiledText::start(const Places &at,
                                const DeclaratorDecl &definition) const {
  auto begin = std::min(at.lookup(definition.getBeginLoc()),
                        at.lookup(definition.getLocation()));
  if (begin >= tokens.size())
    throw std::logic_error("a definition's tokens were not seen");
  while (begin > 0 && !tokens[begin - 1].isAnnotation() &&
         !tokens[begin - 1].isOneOf(tok::semi, tok::r_brace))
    --begin;
  return begin;
}

std::vector<std::string> CompiledText::functions(
    llvm::ArrayRef<const FunctionDecl *> definitions) const {
  std::vector<SourceLocation> ends;
  for (const auto *definition : definitions)
    ends.push_back(definition->getBody()->getEndLoc());
  const auto at = places(
      std::vector<const DeclaratorDecl *>(definitions.begin(),
                                          definitions.end()),
      ends);
  std::vector<std::string> result;
  for (const auto &[definition, last] : llvm::zip_equal(definitions, ends)) {
    const auto begin = start(at, *definition);
    const auto end = at.lookup(last);
    if (end >= tokens.size() || end < begin)
      throw std::logic_error("the end of a function's body was not seen");
    result.push_back(fingerprint(begin, end + 1));
  }
  return result;
}

std::vector<std::string>
CompiledText::variables(llvm::ArrayRef<const VarDecl *> definitions) const {
  const auto at = places(
      std::vector<const DeclaratorDecl *>(definitions.begin(),
                                          definitions.end()),
      {});
  std::vector<std::string> result;
  for (const auto *definition : definitions) {
    const auto begin = start(at, *definition);
    auto end = begin;
    for (std::size_t depth = 0;
         end < tokens.size() && (depth > 0 || tokens[end].isNot(tok::semi));
         ++end) {
      if (tokens[end].isOneOf(tok::l_brace, tok::l_paren))
        ++depth;
      else if (tokens[end].isOneOf(tok::r_brace, tok::r_paren))
        --depth;
    }
    if (end == tokens.size())
      throw std::logic_error("the end of a declaration was not seen");
    result.push_back(fingerprint(begin, end + 1));
  }
  return result;
}

} // namespace lcm
