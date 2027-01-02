#include "source_index/fingerprints.h"

#include "source_index/token_digest.h"

#include <algorithm>

namespace lcm {

namespace tok = clang::tok;

namespace {

using Mark = TokenDigest::Mark;

void addDirective(const Directive &directive, TokenDigest &digest) {
  // C17 6.10.3: the whitespace before `(` decides what the macro is.
  const bool functionLike = directive.kind == DirectiveKind::Define &&
                            macroHead(directive.operands()).functionLike;
  for (std::size_t i = 0; i < directive.tokens.size(); ++i) {
    // `#`, `define`, the name, `(`.
    if (functionLike && i == 3)
      digest.mark(Mark::FunctionLike);
    digest.token(directive.tokens[i].kind, directive.tokens[i].spelling);
  }
  digest.mark(Mark::DirectiveEnd);
}

std::size_t tokenAt(llvm::ArrayRef<SourceToken> tokens, std::size_t start) {
  return static_cast<std::size_t>(
      std::lower_bound(tokens.begin(), tokens.end(), start,
                       [](const SourceToken &token, std::size_t at) {
                         return token.physicalStart < at;
                       }) -
      tokens.begin());
}

std::string written(llvm::ArrayRef<SourceToken> range) {
  TokenDigest digest;
  for (std::size_t i = 0; i < range.size();) {
    if (const auto directive = directiveAt(range.drop_front(i))) {
      addDirective(*directive, digest);
      i += directive->tokens.size();
      continue;
    }
    digest.token(range[i].kind, range[i].spelling);
    ++i;
  }
  return digest.finish();
}

// Splits the tokens outside functions into the outer declarations and the
// directives, in written order.
class OutsideText {
public:
  void directive(const Directive &directive, bool inFunction) {
    interrupt(state.open);
    const auto before = state.open;
    follow(directive.kind);
    if (state.open != before)
      interrupt(state.open);
    if (inFunction)
      return;
    elements.emplace_back();
    auto &element = elements.back();
    addDirective(directive, element.digest);
    element.first = directive.range().start[0];
    element.last = directive.range().end[0];
  }

  // A function separates what is written before it from what follows.
  void function() { state = {}; }

  void token(const SourceToken &token) {
    if (!state.open) {
      state.open = elements.size();
      elements.emplace_back();
      elements.back().first = token.range.start[0];
    }
    auto &element = elements[*state.open];
    element.digest.token(token.kind, token.spelling);
    element.last = std::max(element.last, token.range.end[0]);

    bool ends = false;
    switch (token.kind) {
    case tok::l_brace:
      // Right after `)` outside everything it is a body, not an initializer.
      state.body |= state.depth == 0 && state.afterParen;
      ++state.depth;
      break;
    case tok::l_paren:
      ++state.depth;
      break;
    case tok::r_brace:
    case tok::r_paren:
      state.depth -= state.depth > 0;
      ends = token.kind == tok::r_brace && state.depth == 0 && state.body;
      break;
    case tok::semi:
      ends = state.depth == 0;
      break;
    default:
      break;
    }
    state.afterParen = token.kind == tok::r_paren;
    if (ends)
      state = {};
  }

  std::vector<OutsideElement> finish() {
    std::vector<OutsideElement> result;
    result.reserve(elements.size());
    for (auto &element : elements)
      result.push_back({element.first, element.last, element.digest.finish()});
    return result;
  }

private:
  struct Element {
    TokenDigest digest;
    std::uint32_t first = 0;
    std::uint32_t last = 0;
  };
  struct State {
    std::size_t depth = 0;
    std::optional<std::size_t> open; // The declaration being written.
    bool body = false;               // The open brace is a body's.
    bool afterParen = false;
  };
  struct Group {
    State before;
    bool hasElse = false;
  };

  void interrupt(std::optional<std::size_t> element) {
    if (element)
      elements[*element].digest.mark(Mark::DirectiveWithin);
  }

  // Every arm starts from the state before its group; the last arm's goes on,
  // which without `#else` is the one that is not written.
  void follow(DirectiveKind kind) {
    switch (kind) {
    case DirectiveKind::If:
    case DirectiveKind::Ifdef:
    case DirectiveKind::Ifndef:
      groups.push_back({state});
      break;
    case DirectiveKind::Elif:
    case DirectiveKind::ElifDefined:
    case DirectiveKind::Else:
      if (groups.empty())
        break;
      state = groups.back().before;
      groups.back().hasElse |= kind == DirectiveKind::Else;
      break;
    case DirectiveKind::Endif:
      if (groups.empty())
        break;
      if (!groups.back().hasElse)
        state = groups.back().before;
      groups.pop_back();
      break;
    case DirectiveKind::Define:
    case DirectiveKind::Other:
      break;
    }
  }

  std::vector<Element> elements;
  std::vector<Group> groups;
  State state;
};

} // namespace

void fingerprintTokens(llvm::ArrayRef<SourceToken> tokens,
                       SourceIndex &result) {
  // The functions' tokens as [begin, end), in order and without overlap: two
  // functions can share tokens when their heads are in different arms.
  std::vector<std::pair<std::size_t, std::size_t>> functions;
  for (auto &function : result.functions) {
    const auto begin = tokenAt(tokens, function.anchors.declaration);
    const auto end = tokenAt(tokens, function.anchors.bodyClose) + 1;
    function.written = written(tokens.slice(begin, end - begin));
    functions.emplace_back(begin, end);
  }
  std::sort(functions.begin(), functions.end());

  OutsideText outside;
  auto next = functions.begin();
  std::size_t functionEnd = 0;
  for (std::size_t i = 0; i < tokens.size();) {
    for (; next != functions.end() && next->first <= i; ++next) {
      if (functionEnd <= i)
        outside.function();
      functionEnd = std::max(functionEnd, next->second);
    }
    const bool inFunction = i < functionEnd;
    if (const auto directive = directiveAt(tokens.drop_front(i))) {
      outside.directive(*directive, inFunction);
      i += directive->tokens.size();
      continue;
    }
    if (!inFunction)
      outside.token(tokens[i]);
    ++i;
  }
  result.outside = outside.finish();
}

} // namespace lcm
