#include "source_index/identifiers.h"

#include "clang/Basic/IdentifierTable.h"
#include "llvm/ADT/DenseSet.h"
#include "llvm/ADT/STLExtras.h"

#include <algorithm>

namespace lcm {

namespace tok = clang::tok;

void collectIdentifiers(llvm::ArrayRef<SourceToken> tokens,
                        const clang::LangOptions &language,
                        SourceIndex &result) {
  clang::IdentifierTable words(language);
  llvm::DenseSet<std::size_t> heads;
  for (const auto &function : result.functions)
    heads.insert(function.headNames.begin(), function.headNames.end());

  // The functions in source order whose range may hold the next token: of
  // several ranges, the one that starts last.
  const auto &functions = result.functions;
  std::vector<uint32_t> open;
  std::size_t next = 0;
  const auto functionAt = [&](std::size_t at) -> std::optional<uint32_t> {
    for (; next < functions.size() && functions[next].anchors.declaration <= at;
         ++next)
      open.push_back(static_cast<uint32_t>(next));
    llvm::erase_if(open, [&](uint32_t index) {
      return functions[index].anchors.bodyClose < at;
    });
    if (open.empty())
      return std::nullopt;
    return open.back();
  };

  const auto add = [&](const SourceToken &token, tok::TokenKind before) {
    if (token.kind != tok::raw_identifier || before == tok::period ||
        before == tok::arrow || heads.contains(token.physicalStart) ||
        words.get(token.spelling).getTokenID() != tok::identifier)
      return;
    result.identifiers.push_back({token.spelling.str(), token.range.start[0],
                                  token.rawStart,
                                  functionAt(token.physicalStart)});
  };

  auto before = tok::unknown;
  for (std::size_t i = 0; i < tokens.size();) {
    const auto directive = directiveAt(tokens.drop_front(i));
    if (!directive) {
      add(tokens[i], before);
      before = tokens[i++].kind;
      continue;
    }
    i += directive->tokens.size();
    const auto operands = directive->operands();
    if (directive->kind != DirectiveKind::Define || operands.empty())
      continue;
    const auto head = macroHead(operands);
    const auto begin = result.identifiers.size();
    auto inBody = tok::unknown;
    for (const auto &token : operands.drop_front(head.body)) {
      if (!llvm::is_contained(head.names, token.spelling))
        add(token, inBody);
      inBody = token.kind;
    }
    if (const auto end = result.identifiers.size(); begin < end)
      result.macroBodies.push_back({operands.front().spelling.str(),
                                    static_cast<uint32_t>(begin),
                                    static_cast<uint32_t>(end)});
  }
}

} // namespace lcm
