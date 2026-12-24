#include "source_index/function_boundaries.h"
#include "source_index/source_complexity.h"

#include "llvm/ADT/StringSwitch.h"

#include <algorithm>
#include <optional>
#include <utility>

namespace lcm {
namespace {

using namespace clang;
using Path =
    std::vector<size_t>; // token offsets of the enclosing arm directives
using Header = std::vector<size_t>;
using Tokens = llvm::ArrayRef<SourceToken>;

std::optional<tok::TokenKind> closingFor(tok::TokenKind kind) {
  switch (kind) {
  case tok::l_paren:
    return tok::r_paren;
  case tok::l_square:
    return tok::r_square;
  case tok::l_brace:
    return tok::r_brace;
  default:
    return std::nullopt;
  }
}

bool isType(llvm::StringRef word) {
  return llvm::StringSwitch<bool>(word)
      .Cases("void", "char", "short", "int", "long", "float", "double", true)
      .Cases("signed", "unsigned", "_Bool", "_Complex", true)
      .Default(false);
}

bool isQualifier(llvm::StringRef word) {
  return llvm::StringSwitch<bool>(word)
      .Cases("const", "volatile", "restrict", "_Atomic", true)
      .Default(false);
}

bool isTag(llvm::StringRef word) {
  return word == "struct" || word == "union" || word == "enum";
}

bool isSpecifier(llvm::StringRef word) {
  return isType(word) || isQualifier(word) || isTag(word) ||
         llvm::StringSwitch<bool>(word)
             .Cases("static", "extern", "inline", "_Noreturn", "register", true)
             .Default(false);
}

bool isDecoration(llvm::StringRef word) {
  return word == "__attribute__" || word == "__attribute" ||
         word == "__declspec" || word == "asm" || word == "__asm__" ||
         word == "__asm";
}

bool isName(const SourceToken &token) {
  return token.kind == tok::raw_identifier && !isSpecifier(token.spelling) &&
         !isDecoration(token.spelling) && token.spelling != "typedef";
}

// Only the initial declaration shape is recognized; there is intentionally no
// typedef lookup, expansion, or general C declaration/parameter parser here.
class Declaration {
public:
  Declaration(Tokens tokens, const Header &header)
      : tokens(tokens), header(header) {}

  std::optional<size_t> supportedName() const {
    size_t i = 0;
    bool hasType = false;
    bool typedefLike = false;
    while (i < header.size()) {
      const auto word = at(i).spelling;
      if (isTag(word)) {
        if (hasType || i + 1 >= header.size() || !isName(at(i + 1)))
          return std::nullopt;
        hasType = true;
        i += 2;
      } else if (isSpecifier(word)) {
        if (typedefLike && isType(word))
          return std::nullopt;
        hasType |= isType(word);
        ++i;
      } else if (!hasType && isName(at(i))) {
        hasType = typedefLike = true; // one typedef-like return specifier
        ++i;
      } else {
        break;
      }
    }
    while (i < header.size() && at(i).kind == tok::star) {
      ++i;
      while (i < header.size() && isQualifier(at(i).spelling))
        ++i;
    }
    if (!hasType || i + 2 >= header.size() || !isName(at(i)) ||
        at(i + 1).kind != tok::l_paren ||
        at(header.size() - 1).kind != tok::r_paren ||
        !supportedParameters(i + 2, header.size() - 1))
      return std::nullopt;
    return i;
  }

  // Formal parameters of a header accepted by supportedName(): `()` and
  // `(void)` have none, and a trailing `...` is not a parameter (ADR-004).
  // Commas inside parameter declarators (function pointers, array bounds)
  // are nested and do not separate parameters.
  int64_t parameterCount(size_t name) const {
    const size_t begin = name + 2;
    const size_t end = header.size() - 1;
    if (begin == end || (begin + 1 == end && at(begin).spelling == "void"))
      return 0;
    int64_t count = 1;
    size_t depth = 0;
    for (size_t i = begin; i < end; ++i) {
      const auto kind = at(i).kind;
      if (closingFor(kind))
        ++depth;
      else if (kind == tok::r_paren || kind == tok::r_square ||
               kind == tok::r_brace)
        --depth;
      else if (depth == 0 && kind == tok::comma)
        ++count;
    }
    return count - (at(end - 1).kind == tok::ellipsis ? 1 : 0);
  }

  // Find definite definition-shaped headers even if not in the supported
  // subset. In particular, a bare object initializer, aggregate or
  // pointer-to-function variable does not introduce a function name followed by
  // its parameter list.
  bool definitionCandidate() const {
    if (header.empty() || at(0).spelling == "typedef")
      return false;
    if (oldStyleDeclaration())
      return true;
    size_t depth = 0;
    bool candidate = false;
    for (size_t i = 0; i < header.size(); ++i) {
      const auto kind = at(i).kind;
      if (depth == 0 && (kind == tok::equal || kind == tok::comma))
        return false;
      if (isDecoration(at(i).spelling) && i + 1 < header.size() &&
          at(i + 1).kind == tok::l_paren) {
        i = parenEnd(i + 1);
        if (i >= header.size())
          break;
        continue;
      }
      if (kind == tok::l_paren && i > 0 && isName(at(i - 1)))
        candidate = true;
      if (kind == tok::l_paren && i + 2 < header.size() && isName(at(i + 1))) {
        // A parenthesized direct declarator `(f)(...)` is function-shaped,
        // unlike the pointer-to-function object `(*f)(...)`.
        size_t suffix = i + 2;
        while (suffix < header.size() && at(suffix).kind == tok::r_paren)
          ++suffix;
        candidate |= suffix > i + 2 && suffix < header.size() &&
                     at(suffix).kind == tok::l_paren;
      }
      if (closingFor(kind))
        ++depth;
      else if (depth && (kind == tok::r_paren || kind == tok::r_square ||
                         kind == tok::r_brace))
        --depth;
    }
    return candidate;
  }

  bool aggregateBody() const {
    bool tag = false;
    bool tagName = false;
    for (size_t i = 0; i < header.size(); ++i) {
      const auto word = at(i).spelling;
      if (isDecoration(word) && i + 1 < header.size() &&
          at(i + 1).kind == tok::l_paren) {
        i = parenEnd(i + 1);
        if (i == header.size())
          return false;
      } else if (!tag && isTag(word)) {
        tag = true;
      } else if (tag && !tagName && isName(at(i))) {
        tagName = true;
      } else if (!isSpecifier(word) && word != "typedef") {
        return false;
      }
    }
    return tag;
  }

  // K&R declaration lists have semicolons before the body. Retain a header
  // over such a semicolon only when it follows the old identifier-list shape
  // and has a declaration tail, not when it is just a prototype declaration.
  bool oldStyleDeclaration() const {
    for (size_t i = 1; i + 3 < header.size(); ++i) {
      if (at(i).kind != tok::l_paren || !isName(at(i - 1)))
        continue;
      size_t j = i + 1;
      while (j + 1 < header.size() && isName(at(j)) &&
             at(j + 1).kind == tok::comma)
        j += 2;
      if (j + 2 < header.size() && isName(at(j)) &&
          at(j + 1).kind == tok::r_paren &&
          at(j + 2).kind == tok::raw_identifier &&
          !isDecoration(at(j + 2).spelling))
        return true;
      return false;
    }
    return false;
  }

  const SourceToken &at(size_t i) const { return tokens[header[i]]; }

private:
  size_t parenEnd(size_t open) const {
    size_t depth = 0;
    for (size_t i = open; i < header.size(); ++i) {
      if (at(i).kind == tok::l_paren)
        ++depth;
      else if (at(i).kind == tok::r_paren && --depth == 0)
        return i;
    }
    return header.size();
  }

  bool supportedParameters(size_t begin, size_t end) const {
    if (begin == end)
      return true; // preserve () as written, distinct from (void)
    size_t depth = 0;
    size_t item = begin;
    for (size_t i = begin; i <= end; ++i) {
      const auto kind = at(i).kind;
      if (i == end || (depth == 0 && kind == tok::comma)) {
        if (depth != 0 || item == i)
          return false;
        const auto &first = at(item);
        const bool variadic = first.kind == tok::ellipsis && item > begin &&
                              i == end && i == item + 1;
        // A lone identifier could be an old-style name (not a proven type).
        if (!variadic && !isSpecifier(first.spelling) &&
            !(isName(first) && i > item + 1))
          return false;
        item = i + 1;
        continue;
      }
      if (isDecoration(at(i).spelling) ||
          (depth == 0 && kind != tok::raw_identifier && kind != tok::star &&
           kind != tok::l_paren && kind != tok::l_square &&
           kind != tok::ellipsis))
        return false;
      if (closingFor(kind))
        ++depth;
      else if (kind == tok::r_paren || kind == tok::r_square ||
               kind == tok::r_brace) {
        if (depth == 0)
          return false;
        --depth;
      }
    }
    return true;
  }

  Tokens tokens;
  const Header &header;
};

enum class Role {
  Group,
  ControlCondition,
  FunctionBody,
  Compound,
  Initializer,
  Aggregate,
  OpaqueBrace,
  RecoveryBlock,
};

struct Frame {
  tok::TokenKind closing;
  Role role;

  bool operator==(const Frame &other) const {
    return closing == other.closing && role == other.role;
  }
};

// Only carry lexical context that changes the role of a subsequent opener.
// A non-control ')' does not prove that a type name preceded it.
enum class OpenerContext {
  Plain,
  Control,
  Initializer,
  TagKeyword,
  TagName,
  AfterParen
};

struct State {
  // Each arm starts with the same frames. Replacement-list delimiters never
  // enter them, and an initializer brace is not a compound statement brace.
  std::vector<Frame> frames;
  OpenerContext context = OpenerContext::Plain;
  Header header;
  Path headerPath;
  bool splitHeader = false;
  bool initializer = false;
  std::optional<size_t> body;
  std::optional<size_t> recoveryStart;

  void resetHeader() {
    header.clear();
    headerPath.clear();
    splitHeader = false;
    initializer = false;
    context = OpenerContext::Plain;
  }
};

struct Choice {
  size_t start;
  std::vector<State> entry;
  std::vector<State> exits;
  bool hasElse = false;
  bool hasSyntax = false;
};

struct Candidate {
  size_t start;
  size_t open;
  Path path;
  std::string name;
  std::optional<size_t> nameToken;
  std::string signature;
  std::optional<size_t> end;
  bool ambiguous = false;
  bool omitted = false;
  int64_t parameters = 0;
};

// A bound on distinct structural states, not on source arms or configurations.
constexpr size_t kStructureStateLimit = 64;

class Scanner {
public:
  Scanner(Tokens tokens, SourceIndex &result)
      : tokens(tokens), result(result) {}

  void run() {
    for (size_t i = 0; i < tokens.size() && !limited;) {
      if (const auto pp = directiveAt(tokens.drop_front(i))) {
        directive(i, pp->kind);
        i += pp->tokens.size();
      } else {
        if (!choices.empty())
          choices.back().hasSyntax = true;
        step(i++);
      }
    }
    if (!limited) {
      for (const auto &state : states) {
        if (state.body) {
          auto &body = candidates[*state.body];
          body.ambiguous = true;
          body.end = tokens.size() - 1;
        } else if (state.recoveryStart) {
          ambiguous(*state.recoveryStart, tokens.size() - 1);
        } else if (Declaration(tokens, state.header).definitionCandidate()) {
          ambiguous(state.header.front(), tokens.size() - 1);
        }
      }
    }
    finish();
  }

private:
  bool sameHeader(const Header &a, const Header &b) const {
    return std::equal(a.begin(), a.end(), b.begin(), b.end(),
                      [&](size_t x, size_t y) {
                        return tokens[x].kind == tokens[y].kind &&
                               tokens[x].spelling == tokens[y].spelling;
                      });
  }

  void addState(std::vector<State> &set, State incoming) const {
    for (auto &prior : set) {
      if (prior.frames != incoming.frames ||
          prior.context != incoming.context ||
          prior.initializer != incoming.initializer ||
          prior.body != incoming.body ||
          !sameHeader(prior.header, incoming.header))
        continue;

      // Spelling and roles drive the scan; physical provenance drives whether
      // a range/ID can be published. Coalescing states never heals a split.
      prior.splitHeader |= incoming.splitHeader ||
                           prior.header != incoming.header ||
                           prior.headerPath != incoming.headerPath;
      if (!incoming.header.empty() &&
          incoming.header.front() < prior.header.front()) {
        prior.header = std::move(incoming.header);
        prior.headerPath = std::move(incoming.headerPath);
      }
      if (incoming.recoveryStart &&
          (!prior.recoveryStart ||
           *incoming.recoveryStart < *prior.recoveryStart))
        prior.recoveryStart = incoming.recoveryStart;
      return;
    }
    set.push_back(std::move(incoming));
  }

  void directive(size_t i, DirectiveKind kind) {
    if (kind == DirectiveKind::If || kind == DirectiveKind::Ifdef ||
        kind == DirectiveKind::Ifndef) {
      choices.push_back({i, states, {}, false, false});
      path.push_back(i);
    } else if (kind == DirectiveKind::Elif || kind == DirectiveKind::Else ||
               kind == DirectiveKind::Endif) {
      if (choices.empty())
        return; // P owns malformed directive diagnostics.
      auto &choice = choices.back();
      if (!mergeExits(choice, states, i))
        return;
      if (kind != DirectiveKind::Endif) {
        choice.hasElse |= kind == DirectiveKind::Else;
        states = choice.entry;
        path.back() = i;
      } else {
        if (!choice.hasElse && !mergeExits(choice, choice.entry, i))
          return;
        const bool hasSyntax = choice.hasSyntax;
        states = std::move(choice.exits);
        choices.pop_back();
        path.pop_back();
        if (hasSyntax && !choices.empty())
          choices.back().hasSyntax = true;
      }
    }
  }

  bool mergeExits(Choice &choice, const std::vector<State> &incoming,
                  size_t reached) {
    std::vector<State> merged;
    auto merge = [&](State exit) {
      if (choice.hasSyntax && !exit.header.empty() &&
          exit.header.front() < choice.start) {
        exit.splitHeader = true;
        // Once a choice inside a named parameter list has made the signature
        // unknowable, retain its common function-shaped prefix and each
        // distinct delimiter state, not a product of spellings. No suffix is
        // selected and this prefix is never used as an output signature.
        if (!exit.frames.empty() &&
            exit.frames.front().closing == tok::r_paren) {
          const auto fork = std::lower_bound(exit.header.begin(),
                                             exit.header.end(), choice.start);
          Header prefix(exit.header.begin(), fork);
          if (Declaration(tokens, prefix).definitionCandidate())
            exit.header = std::move(prefix);
        }
      }
      addState(merged, std::move(exit));
      return merged.size() <= kStructureStateLimit;
    };
    // Earlier arms may have been empty. Re-apply the same normalization now
    // that a later arm may have supplied syntax to the enclosing choice.
    for (const auto *group :
         {static_cast<const std::vector<State> *>(&choice.exits), &incoming}) {
      for (const auto &exit : *group) {
        if (!merge(exit)) {
          stopAtLimit(choice.start, reached);
          return false;
        }
      }
    }
    choice.exits = std::move(merged);
    return true;
  }

  void step(size_t i) {
    std::optional<size_t> opened;
    if (states.size() == 1) {
      auto &state = states.front();
      token(state, i, state.frames.empty(), opened);
      return;
    }
    std::vector<State> next;
    const bool atTopLevel =
        std::all_of(states.begin(), states.end(), [&](const State &s) {
          return s.frames.empty() && !s.initializer &&
                 sameHeader(s.header, states.front().header);
        });
    for (auto &state : states) {
      token(state, i, atTopLevel, opened);
      addState(next, std::move(state));
    }
    states = std::move(next);
  }

  static Role innerBrace(const State &state) {
    switch (state.context) {
    case OpenerContext::Initializer:
      return Role::Initializer;
    case OpenerContext::TagKeyword:
    case OpenerContext::TagName:
      return Role::Aggregate;
    case OpenerContext::AfterParen:
      return Role::OpaqueBrace;
    default:
      return Role::Compound;
    }
  }

  static OpenerContext afterToken(const State &state,
                                  const SourceToken &token) {
    if (token.kind == tok::equal ||
        (token.kind == tok::comma &&
         state.frames.back().role == Role::Initializer))
      return OpenerContext::Initializer;
    if (token.kind == tok::raw_identifier) {
      const auto word = token.spelling;
      if (word == "if" || word == "while" || word == "for" || word == "switch")
        return OpenerContext::Control;
      if (isTag(word))
        return OpenerContext::TagKeyword;
      if (state.context == OpenerContext::TagKeyword && isName(token))
        return OpenerContext::TagName;
    }
    return OpenerContext::Plain;
  }

  // The members of an aggregate are not part of the declaration that the
  // header describes, only its braces are. Keeping them would make every
  // `#if`-guarded member a distinct state, and forking outside a function
  // body is never needed (ADR-018).
  static bool insideAggregate(const State &state, tok::TokenKind kind) {
    for (size_t k = 0; k < state.frames.size(); ++k)
      if (state.frames[k].role == Role::Aggregate)
        return !(k + 1 == state.frames.size() &&
                 kind == state.frames[k].closing);
    return false;
  }

  void token(State &state, size_t i, bool atTopLevel,
             std::optional<size_t> &opened) {
    const auto &sourceToken = tokens[i];
    const auto kind = sourceToken.kind;
    auto brace = Role::Compound;
    if (state.frames.empty()) {
      if (kind == tok::semi) {
        if (Declaration(tokens, state.header).oldStyleDeclaration())
          state.header.push_back(i);
        else
          state.resetHeader();
        return;
      }
      if (kind == tok::r_brace || kind == tok::r_paren ||
          kind == tok::r_square) {
        ambiguous(state.header.empty() ? i : state.header.front(), i);
        state.resetHeader();
        return;
      }
      if (kind == tok::equal &&
          !Declaration(tokens, state.header).oldStyleDeclaration()) {
        state.resetHeader();
        state.initializer = true;
      }
      const Declaration declaration(tokens, state.header);
      // Initializers and recovery blocks balance their own delimiters; neither
      // supplies tokens to the next declarator. Aggregates, by contrast, still
      // form part of their enclosing declaration after the matching brace.
      if (state.initializer) {
        brace = Role::Initializer;
      } else if (kind == tok::l_brace && state.header.empty()) {
        brace = Role::RecoveryBlock;
        state.recoveryStart = i;
      } else if (kind == tok::l_brace && !declaration.aggregateBody()) {
        brace = Role::FunctionBody;
        beginBody(state, i, atTopLevel && declaration.definitionCandidate(),
                  opened);
      } else {
        brace = Role::Aggregate;
        if (state.header.empty())
          state.headerPath = path;
        state.header.push_back(i);
        state.splitHeader |= !atTopLevel;
      }
    } else {
      brace = innerBrace(state);
      if (!state.body && !state.initializer && !state.recoveryStart &&
          !insideAggregate(state, kind))
        state.header.push_back(i);
    }

    if (const auto closing = closingFor(kind)) {
      auto role = Role::Group;
      if (kind == tok::l_brace)
        role = brace;
      else if (kind == tok::l_paren && state.context == OpenerContext::Control)
        role = Role::ControlCondition;
      state.frames.push_back({*closing, role});
      state.context = role == Role::Initializer ? OpenerContext::Initializer
                                                : OpenerContext::Plain;
    } else if (kind == tok::r_brace || kind == tok::r_paren ||
               kind == tok::r_square) {
      const auto frame = state.frames.back();
      if (frame.closing != kind) {
        // Do not manufacture a resynchronization point from a mismatched token.
        if (state.body)
          candidates[*state.body].ambiguous = true;
        else if (!state.header.empty())
          state.splitHeader = true;
        return;
      }
      state.frames.pop_back();
      state.context = !state.frames.empty() && kind == tok::r_paren &&
                              frame.role != Role::ControlCondition
                          ? OpenerContext::AfterParen
                          : OpenerContext::Plain;
      if (frame.role == Role::FunctionBody) {
        auto &body = candidates[*state.body];
        body.ambiguous |= path != body.path || (body.end && *body.end != i);
        body.end = i;
        state.body.reset();
      } else if (frame.role == Role::RecoveryBlock) {
        state.recoveryStart.reset();
        state.resetHeader();
      }
    } else if (!state.frames.empty()) {
      state.context = afterToken(state, sourceToken);
    }
  }

  void beginBody(State &state, size_t open, bool unambiguousShape,
                 std::optional<size_t> &opened) {
    const auto start = state.header.front();
    const Declaration declaration(tokens, state.header);
    bool split =
        state.splitHeader || state.headerPath != path || !unambiguousShape;
    if (!opened) {
      Candidate body{start,        open, path,         {},
                     std::nullopt, {},   std::nullopt, split};
      if (!split) {
        if (auto name = declaration.supportedName()) {
          body.nameToken = state.header[*name];
          body.name = tokens[*body.nameToken].spelling.str();
          body.parameters = declaration.parameterCount(*name);
          for (size_t token : state.header) {
            if (!body.signature.empty())
              body.signature += ' ';
            body.signature += tokens[token].spelling.str();
          }
        }
      }
      opened = candidates.size();
      candidates.push_back(std::move(body));
    } else {
      auto &body = candidates[*opened];
      body.start = std::min(body.start, start);
      body.ambiguous = true; // incompatible headers met the same opening brace
    }
    state.body = opened;
    state.resetHeader();
  }

  void stopAtLimit(size_t start, size_t reached) {
    // Do not keep an arbitrary subset. The remaining text has no proven
    // restart state. Retain earlier completed definitions and lexical counts.
    limited = true;
    auto abandon = [&](const std::vector<State> &pending) {
      for (const auto &state : pending) {
        if (!state.header.empty())
          start = std::min(start, state.header.front());
        if (state.recoveryStart)
          start = std::min(start, *state.recoveryStart);
        if (state.body) {
          auto &body = candidates[*state.body];
          start = std::min(start, body.start);
          body.omitted = true;
        }
      }
    };
    abandon(states);
    for (const auto &choice : choices) {
      abandon(choice.entry);
      abandon(choice.exits);
    }
    const auto position = tokens[reached].range.start;
    result.diagnostics.push_back(
        {"source_structure_state_limit",
         "Source structure exceeded " + std::to_string(kStructureStateLimit) +
             " distinct states at " + std::to_string(position[0]) + ":" +
             std::to_string(position[1]),
         range(start, tokens.size() - 1)});
  }

  SourceRange range(size_t start, size_t end) const {
    return {tokens[start].range.start, tokens[end].range.end};
  }

  void ambiguous(size_t start, size_t end) {
    result.diagnostics.push_back(
        {"ambiguous_source_range",
         "Cannot establish a unique source function boundary",
         range(start, end)});
  }

  void finish() {
    for (auto &body : candidates) {
      if (body.omitted)
        continue;
      if (body.ambiguous || !body.end) {
        ambiguous(body.start, body.end.value_or(tokens.size() - 1));
      } else if (body.name.empty()) {
        result.diagnostics.push_back({"unsupported_source_function_declarator",
                                      "Unsupported source function declarator",
                                      range(body.start, *body.end)});
      } else {
        std::vector<Position> conditionPath;
        for (size_t arm : body.path)
          conditionPath.push_back(tokens[arm].range.start);
        result.functions.push_back({std::move(body.name),
                                    std::move(body.signature),
                                    std::move(conditionPath),
                                    range(body.start, *body.end),
                                    scanBranchComplexity(tokens.slice(
                                        body.open, *body.end - body.open + 1)),
                                    body.parameters,
                                    {tokens[body.start].physicalStart,
                                     tokens[*body.nameToken].physicalStart,
                                     tokens[body.open].physicalStart,
                                     tokens[*body.end].physicalStart}});
      }
    }
    auto byStart = [](const auto &a, const auto &b) {
      return a.range.start < b.range.start;
    };
    std::stable_sort(result.functions.begin(), result.functions.end(), byStart);
  }

  Tokens tokens;
  SourceIndex &result;
  std::vector<State> states{State{}};
  std::vector<Choice> choices;
  std::vector<Candidate> candidates;
  Path path;
  bool limited = false;
};

} // namespace

void findFunctions(llvm::ArrayRef<SourceToken> tokens, SourceIndex &result) {
  Scanner(tokens, result).run();
}

} // namespace lcm
