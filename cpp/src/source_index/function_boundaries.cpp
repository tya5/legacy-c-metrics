#include "source_index/function_boundaries.h"
#include "source_index/directives.h"
#include "source_index/pair_tokens.h"
#include "source_index/source_complexity.h"

#include "llvm/ADT/StringSwitch.h"

#include <algorithm>
#include <cstdint>
#include <iterator>
#include <limits>
#include <map>
#include <optional>
#include <set>
#include <string>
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

bool isControlWord(llvm::StringRef word) {
  return llvm::StringSwitch<bool>(word)
      .Cases("if", "else", "for", "while", "do", "switch", true)
      .Cases("case", "default", "return", "goto", "sizeof", true)
      .Default(false);
}

// Only the physical declaration shape is recognized (ADR-001): there is
// intentionally no typedef lookup, no macro expansion, and no general C
// declaration/parameter parser here. A header is a function definition head
// when it is `words... NAME ( parameters )`, optionally followed by attribute
// groups or a K&R declaration list. The words before NAME are specifiers,
// tags, `*`, attribute groups, macro calls (ADR-025 R4, ADR-101), or
// identifiers we cannot classify (macros and typedef names alike); none of them
// is interpreted.
class Declaration {
public:
  Declaration(Tokens tokens, const Header &header)
      : tokens(tokens), header(header) {}

  struct Head {
    size_t name;
    size_t close;      // the ')' that ends the parameter list
    bool identifiers;  // the list is only identifiers: `(a, b)`, `(T)`
    size_t tail;       // first token after the parameter list and attributes
    // ADR-108: another call follows and no type precedes this one.
    bool maybeMacro = false;
  };

  std::optional<Head> head() const {
    size_t i = 0;
    bool type = false; // a word so far may be the return type
    std::optional<size_t> name;
    bool maybeMacro = false;
    while (i < header.size() && !name) {
      const auto &token = at(i);
      if (isDecoration(token.spelling) && next(i, tok::l_paren)) {
        i = parenEnd(i + 1) + 1;
      } else if (token.kind == tok::star) {
        type = true;
        ++i;
      } else if (token.kind != tok::raw_identifier ||
                 token.spelling == "typedef" || isControlWord(token.spelling)) {
        return std::nullopt;
      } else if (isTag(token.spelling)) {
        if (i + 1 >= header.size() || !isName(at(i + 1)))
          return std::nullopt;
        type = true;
        i += 2;
      } else if (!isSpecifier(token.spelling) && next(i, tok::l_paren)) {
        const size_t close = parenEnd(i + 1);
        if (leadingCall(close)) {
          i = close + 1; // ADR-025 R4: a macro call before the head
          continue;
        }
        name = !type && wrapsReturnType(close) ? close + 1 : i;
        maybeMacro = !type && name == i && callAt(close + 1);
      } else {
        type |= isType(token.spelling) || isName(token);
        ++i;
      }
    }
    if (!name)
      return std::nullopt;
    const size_t close = parenEnd(*name + 1);
    if (close >= header.size())
      return std::nullopt;
    const auto identifiers = identifierList(*name + 2, close);
    if (!identifiers && !supportedParameters(*name + 2, close))
      return std::nullopt;
    return Head{*name, close, identifiers, tailAfter(close), maybeMacro};
  }

  std::optional<size_t> supportedName() const {
    const auto found = head();
    if (!found)
      return std::nullopt;
    if (found->tail == header.size())
      return found->name;
    // Only a K&R declaration list may follow the parameters. Each of its
    // declarations ends with ';' before the body's '{'. ADR-108: with a second
    // call behind the list, the first may be a macro (`EXPORT(T) f(a) T a;`
    // has the tokens of `f(a) ATTR(x) T a;`), so neither is named.
    if (!found->maybeMacro && found->identifiers && knrDeclarations(*found) &&
        at(header.size() - 1).kind == tok::semi)
      return found->name;
    return std::nullopt;
  }

  // Formal parameters of a header accepted by supportedName(): `()` and
  // `(void)` have none, and a trailing `...` is not a parameter (ADR-004).
  // Commas inside parameter declarators (function pointers, array bounds)
  // are nested and do not separate parameters. A K&R list counts its
  // identifiers.
  int64_t parameterCount(size_t name) const {
    const size_t begin = name + 2;
    const size_t end = parenEnd(name + 1);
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

  // The tokens between the parentheses of the parameters of `name`.
  std::string parameterList(size_t name) const {
    std::string list;
    for (size_t i = name + 2; i < parenEnd(name + 1); ++i) {
      if (!list.empty())
        list += ' ';
      list += at(i).spelling.str();
    }
    return list;
  }

  // `extern "C"`: a linkage specification, not a function head (ADR-025 R1).
  bool linkageSpecification() const {
    return header.size() == 2 && at(0).kind == tok::raw_identifier &&
           at(0).spelling == "extern" && at(1).kind == tok::string_literal;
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
      } else if (!tag && isName(at(i)) && !next(i, tok::l_paren)) {
        // A macro word before the tag, e.g. `PACK_STRUCT_BEGIN struct x {`.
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
  // and its first declaration names a listed identifier, not when it is just
  // a prototype followed by a macro such as `f(a, b) PRIVILEGED_FUNCTION;`.
  bool oldStyleDeclaration() const {
    const auto found = head();
    return found && found->identifiers && knrDeclarations(*found);
  }

  const SourceToken &at(size_t i) const { return tokens[header[i]]; }

private:
  // ADR-025 R4: `NAME(...)` closed at `close` is a macro call that precedes
  // the head, not the head's name, when what follows it is a declaration
  // word and a function name with its parameters comes later (`F(x) int g()`,
  // not `f(a, b) int a;` or `f(void) ATTRIBUTE(x)`).
  bool leadingCall(size_t close) const {
    if (close + 1 >= header.size())
      return false;
    const auto &after = at(close + 1);
    if (after.kind != tok::raw_identifier || isControlWord(after.spelling))
      return false;
    if (!isSpecifier(after.spelling) &&
        !(isName(after) && !next(close + 1, tok::l_paren)))
      return false;
    for (size_t i = close + 2; i + 1 < header.size(); ++i)
      if (isName(at(i)) && at(i + 1).kind == tok::l_paren)
        return true;
    return false;
  }

  // `NAME(` at `i`.
  bool callAt(size_t i) const {
    return next(i, tok::l_paren) && isName(at(i)) &&
           !isControlWord(at(i).spelling);
  }

  // ADR-101: `NAME(...)` closed at `close`, with no type before it, wraps the
  // return type when what follows it is the rest of the head: a name with the
  // parameters of a prototype (`EXPORT(int) f(void)`, not `f(a) ATTR(x)`).
  bool wrapsReturnType(size_t close) const {
    const size_t name = close + 1;
    if (!callAt(name))
      return false;
    const size_t end = parenEnd(name + 1);
    return end < header.size() && supportedParameters(name + 2, end) &&
           tailAfter(end) == header.size();
  }

  // The first token after the ')' at `close` and the attributes behind it.
  size_t tailAfter(size_t close) const {
    size_t tail = close + 1;
    while (tail < header.size() && isDecoration(at(tail).spelling) &&
           next(tail, tok::l_paren))
      tail = parenEnd(tail + 1) + 1;
    return tail;
  }

  bool next(size_t i, tok::TokenKind kind) const {
    return i + 1 < header.size() && at(i + 1).kind == kind;
  }

  // `(a, b)` and `(T)`: only identifiers, as in a K&R list or an unexpanded
  // macro's arguments. It is not a prototype, which has types.
  bool identifierList(size_t begin, size_t end) const {
    if (begin == end)
      return false;
    for (size_t i = begin; i < end; ++i)
      if (i % 2 == begin % 2 ? !isName(at(i)) : at(i).kind != tok::comma)
        return false;
    return (end - begin) % 2 == 1;
  }

  // The first declaration after the identifier list has a type and a
  // declarator, and the declarator names one of the listed identifiers.
  bool knrDeclarations(const Head &head) const {
    if (head.tail >= header.size())
      return false;
    size_t end = head.tail;
    while (end < header.size() && at(end).kind != tok::semi)
      ++end;
    if (end - head.tail < 2)
      return false;
    for (size_t i = head.tail; i < end; ++i)
      for (size_t j = head.name + 2; j < head.close; j += 2)
        if (at(i).kind == tok::raw_identifier &&
            at(i).spelling == at(j).spelling)
          return true;
    return false;
  }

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

// ADR-025 R2: the arm combinations that reach one structural state are not
// kept apart, but what they did is: which arms they entered and which
// (`{`, `}`) pairs they closed. Facts form a DAG; a state points at the node of
// everything its combinations have done, and joining states joins nodes. What a
// pair or an arm means is decided at the end of the file, from the states that
// stayed (those a conditional group's arms combined into a valid translation
// unit) and the ones that were dropped.
constexpr uint32_t kNoFact = std::numeric_limits<uint32_t>::max();

// Arm: the combinations entered an arm; NotArm: they took none of a group's
// arms there (the unwritten `#else` of an `#if` without one); Head: they read
// a `{` that others read as a block with no head (ADR-108).
enum class FactKind : uint8_t { Join, Arm, NotArm, Close, Head };

struct Fact {
  FactKind kind;
  uint32_t parent[2];
  size_t a; // Arm: the arm; Close: the candidate; Head: the token of the `{`
  size_t b; // Close: the token of the `}`
};

// The tokens of one arm of a conditional group: [first, end).
struct Arm {
  size_t first;
  size_t end = std::numeric_limits<size_t>::max();
  // The arm in the file's `arms` (ADR-027), which profiles select.
  size_t fileArm = 0;
};

enum class Role {
  Group,
  ControlCondition,
  FunctionBody,
  Compound,
  Initializer,
  Aggregate,
  OpaqueBrace,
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
  // The head began before a conditional group that closed inside it, or in
  // another arm than the one that now holds the rest of it (ADR-025 R3).
  bool splitHeader = false;
  // A conditional group was inside the parameter list: the rest of the list is
  // kept, not the arms' own lists (ADR-025 R3).
  bool parameterFork = false;
  // The head cannot be proven: an aggregate that is not at the top level, or a
  // delimiter that does not match.
  bool brokenHeader = false;
  bool initializer = false;
  std::optional<size_t> body;
  // What the arm combinations merged into this state have seen (ADR-025 R2).
  uint32_t fact = kNoFact;
  // ADR-025 (Issue #114): the arms the state may take in the next group of a
  // condition that comes again (the same directives, no macro changed
  // between), by the key of the condition, sorted. The number of arms stands
  // for none of them. A key not held allows every arm.
  std::vector<std::pair<uint32_t, std::vector<uint32_t>>> bound;

  void resetHeader() {
    header.clear();
    headerPath.clear();
    splitHeader = false;
    parameterFork = false;
    brokenHeader = false;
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
  size_t arm = 0; // the arm being scanned
  std::vector<size_t> armIds; // every arm of the group
  // ADR-025 (Issue #114): the group as `Conditions` knows it.
  size_t group = 0;
};

// ADR-025 (Issue #114): the conditional groups of the file, in the order of
// their opening directives, with which of them must choose as an earlier one.
// Two groups have the same condition when every directive of both (`#elif` and
// `#else` included) has the same kind and tokens. A later group is bound to an
// earlier one of the same condition when no `#define`, `#undef`, `#include`,
// `#include_next`, `#import` or `#pragma` is between their opening directives:
// the same expression of the same macros has the same value. A condition that
// names `__LINE__` or `__COUNTER__` is not bound: its value may change. A state
// that passes such a directive drops every choice it holds.
class Conditions {
public:
  explicit Conditions(llvm::ArrayRef<SourceToken> tokens) {
    struct Open {
      size_t group;
      std::string key;
      bool changing = false;
      uint32_t arms = 0;
      bool hasElse = false;
    };
    std::vector<Open> open;
    std::vector<std::string> keys;
    std::vector<uint32_t> groupWays;
    std::vector<bool> bindable;
    for (size_t i = 0; i < tokens.size();) {
      const auto directive = directiveAt(tokens.drop_front(i));
      if (!directive) {
        ++i;
        continue;
      }
      const auto kind = directive->kind;
      const bool opens = kind == DirectiveKind::If ||
                         kind == DirectiveKind::Ifdef ||
                         kind == DirectiveKind::Ifndef;
      const bool continues =
          kind == DirectiveKind::Elif || kind == DirectiveKind::ElifDefined ||
          kind == DirectiveKind::Else || kind == DirectiveKind::Endif;
      if (opens) {
        groupAt.emplace(i, opens_.size());
        opens_.push_back(i);
        keys.emplace_back();
        groupWays.push_back(0);
        bindable.push_back(false);
        open.push_back({opens_.size() - 1, {}});
      }
      if ((opens || continues) && !open.empty()) {
        auto &group = open.back();
        for (const auto &token : directive->tokens.drop_front()) {
          group.key += token.spelling;
          group.key += '\n';
          group.changing |=
              token.spelling == "__LINE__" || token.spelling == "__COUNTER__";
        }
        group.key += '\0';
        if (kind != DirectiveKind::Endif)
          ++group.arms;
        group.hasElse |= kind == DirectiveKind::Else;
        if (kind == DirectiveKind::Endif) {
          if (!group.changing) {
            keys[group.group] = std::move(group.key);
            groupWays[group.group] = group.arms + (group.hasElse ? 0 : 1);
            bindable[group.group] = true;
          }
          open.pop_back();
        }
      } else if (changesMacros(*directive)) {
        changes.push_back(i);
      }
      i += directive->tokens.size();
    }
    next.assign(opens_.size(), kNone);
    key.assign(opens_.size(), kNone);
    std::map<std::string, uint32_t> ids;
    std::map<uint32_t, size_t> last; // by key: the latest group
    for (size_t group = 0; group < opens_.size(); ++group) {
      if (!bindable[group])
        continue;
      const auto id =
          ids.emplace(keys[group], static_cast<uint32_t>(ids.size()))
              .first->second;
      key[group] = id;
      if (id == ways_.size())
        ways_.push_back(groupWays[group]);
      if (const auto found = last.find(id); found != last.end()) {
        const auto earlier = found->second;
        const auto change =
            std::upper_bound(changes.begin(), changes.end(), opens_[earlier]);
        if (change == changes.end() || *change > opens_[group])
          next[earlier] = group;
      }
      last[id] = group;
    }
  }

  // The group opened by the directive at token `i`.
  size_t at(size_t i) const { return groupAt.at(i); }
  // The key of the group's condition, if it can be bound.
  std::optional<uint32_t> keyOf(size_t group) const {
    if (key[group] == kNone)
      return std::nullopt;
    return static_cast<uint32_t>(key[group]);
  }
  // Whether a later group must choose as this one.
  bool boundLater(size_t group) const { return next[group] != kNone; }
  // The ways a group of the condition `key` can be chosen: each arm, and
  // none of them when it has no `#else`.
  uint32_t ways(uint32_t key) const { return ways_[key]; }
  // Whether the directive at token `i` may change a macro.
  bool changesAt(size_t i) const {
    return std::binary_search(changes.begin(), changes.end(), i);
  }

private:
  // A directive after which a macro may differ.
  static bool changesMacros(const Directive &directive) {
    if (directive.kind == DirectiveKind::Define)
      return true;
    if (directive.kind != DirectiveKind::Other || directive.tokens.size() < 2)
      return false;
    const auto name = directive.tokens[1].spelling;
    return name == "undef" || name == "include" || name == "include_next" ||
           name == "import" || name == "pragma";
  }

  static constexpr size_t kNone = std::numeric_limits<size_t>::max();
  std::vector<size_t> opens_;
  std::map<size_t, size_t> groupAt;
  std::vector<size_t> next;
  std::vector<size_t> key;
  std::vector<uint32_t> ways_;
  std::vector<size_t> changes;
};

// A body `{` that follows a function-shaped head. Each `}` that closes it in
// a state that stays makes one source function: the (`{`, `}`) pair (ADR-025).
// Every state that reaches the `{` brings its own head (ADR-025 R3). A top-level
// block that a state reaches with no head is a candidate of its own, which no
// head is added to (ADR-108).
struct Candidate {
  size_t start;
  size_t open;
  bool headless = false;
  bool ambiguous = false;
  bool omitted = false;
  // The scan already reported it as open at the end of the file.
  bool reported = false;
  // The heads that meet at the `{`, and whether a conditional group was inside
  // a parameter list.
  std::vector<Header> heads;
  // Per head: it began in another arm than the one that holds its end, or
  // before a conditional group that closed inside it. Only `describe` reads it.
  std::vector<bool> headSpread;
  bool parameterFork = false;
  // Some head is spread over conditional arms: it began in another arm than
  // the one that holds its end.
  bool spread = false;
  // Set by `describe`, once all the heads are known.
  std::vector<std::string> names; // distinct, in order of appearance
  std::optional<size_t> nameToken;
  std::vector<size_t> headNames; // Of every head, the name's token.
  std::string signature;
  std::optional<int64_t> parameters;
  bool described = false;
};

// A bound on distinct structural states, not on source arms or configurations.
constexpr size_t kStructureStateLimit = 64;

class Scanner {
public:
  Scanner(Tokens tokens, SourceIndex &result)
      : tokens(tokens), result(result), conditions(tokens) {}

  void run() {
    for (size_t i = 0; i < tokens.size() && !limited;) {
      if (const auto pp = directiveAt(tokens.drop_front(i))) {
        directive(i, i + pp->tokens.size(), pp->kind);
        i += pp->tokens.size();
      } else {
        if (!choices.empty())
          choices.back().hasSyntax = true;
        step(i++);
      }
    }
    if (!limited)
      endOfFile();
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

  uint32_t addFact(FactKind kind, uint32_t first, uint32_t second, size_t a,
                   size_t b) {
    facts.push_back({kind, {first, second}, a, b});
    return static_cast<uint32_t>(facts.size() - 1);
  }

  // The union of what two sets of arm combinations have done.
  uint32_t joinFacts(uint32_t first, uint32_t second) {
    if (first == second || second == kNoFact)
      return first;
    if (first == kNoFact)
      return second;
    return addFact(FactKind::Join, first, second, 0, 0);
  }

  // ADR-025 (Issue #114): the bindings that allow exactly the choices of
  // either state, when they differ in at most one key: there the arms allowed
  // are the union, and a key that one state does not hold is free, as is one
  // whose union is every way of its groups. States that differ in two keys are
  // kept apart: the union of each would allow a combination neither allows.
  std::optional<std::vector<std::pair<uint32_t, std::vector<uint32_t>>>>
  joinBound(const State &one, const State &other) const {
    const auto &a = one.bound;
    const auto &b = other.bound;
    std::vector<std::pair<uint32_t, std::vector<uint32_t>>> joined;
    bool differs = false;
    size_t i = 0, j = 0;
    while (i < a.size() || j < b.size()) {
      if (i < a.size() && j < b.size() && a[i] == b[j]) {
        joined.push_back(a[i]);
        ++i, ++j;
        continue;
      }
      if (differs)
        return std::nullopt;
      differs = true;
      if (i < a.size() && j < b.size() && a[i].first == b[j].first) {
        std::vector<uint32_t> arms;
        std::set_union(a[i].second.begin(), a[i].second.end(),
                       b[j].second.begin(), b[j].second.end(),
                       std::back_inserter(arms));
        if (arms.size() < conditions.ways(a[i].first))
          joined.emplace_back(a[i].first, std::move(arms));
        ++i, ++j;
      } else if (j == b.size() || (i < a.size() && a[i].first < b[j].first)) {
        ++i;
      } else {
        ++j;
      }
    }
    return joined;
  }

  void addState(std::vector<State> &set, State incoming) {
    for (auto prior = set.begin(); prior != set.end(); ++prior) {
      if (prior->frames != incoming.frames ||
          prior->context != incoming.context ||
          prior->initializer != incoming.initializer ||
          prior->body != incoming.body ||
          !sameHeader(prior->header, incoming.header))
        continue;
      auto bound = joinBound(*prior, incoming);
      if (!bound)
        continue;

      prior->fact = joinFacts(prior->fact, incoming.fact);
      // Spelling and roles drive the scan; physical provenance drives whether
      // a range/ID can be published. Coalescing states never heals a split.
      prior->splitHeader |= incoming.splitHeader ||
                            prior->header != incoming.header ||
                            prior->headerPath != incoming.headerPath;
      prior->parameterFork |= incoming.parameterFork;
      prior->brokenHeader |= incoming.brokenHeader;
      if (!incoming.header.empty() &&
          incoming.header.front() < prior->header.front()) {
        prior->header = std::move(incoming.header);
        prior->headerPath = std::move(incoming.headerPath);
      }
      if (prior->bound == *bound)
        return;
      // The joined state allows more: it may now join another one.
      prior->bound = std::move(*bound);
      incoming = std::move(*prior);
      set.erase(prior);
      addState(set, std::move(incoming));
      return;
    }
    set.push_back(std::move(incoming));
  }

  // `next` is the first token after the directive: where its arm starts.
  void directive(size_t i, size_t next, DirectiveKind kind) {
    if (kind == DirectiveKind::If || kind == DirectiveKind::Ifdef ||
        kind == DirectiveKind::Ifndef) {
      choices.push_back({i, states, {}, false, false, 0, {}, conditions.at(i)});
      enterArm(choices.back(), i, next);
      path.push_back(i);
    } else if (conditions.changesAt(i)) {
      // ADR-025 (Issue #114): after it, a condition may have another value.
      for (auto &state : states)
        state.bound.clear();
    } else if (kind == DirectiveKind::Elif ||
               kind == DirectiveKind::ElifDefined ||
               kind == DirectiveKind::Else || kind == DirectiveKind::Endif) {
      if (choices.empty())
        return; // P owns malformed directive diagnostics.
      auto &choice = choices.back();
      if (!mergeExits(choice, states, i))
        return;
      arms[choice.arm].end = i;
      if (kind != DirectiveKind::Endif) {
        choice.hasElse |= kind == DirectiveKind::Else;
        states = choice.entry;
        enterArm(choice, i, next);
        path.back() = i;
      } else {
        if (!choice.hasElse && !mergeExits(choice, notTaken(choice), i))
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

  // ADR-025 (Issue #114): of `from`, the states that may take the arm
  // `chosen` of the group (its number of arms: none of them), each holding the
  // choice while a later group must choose as this one.
  std::vector<State> choosing(const Choice &choice, std::vector<State> from,
                              uint32_t chosen) const {
    const auto key = conditions.keyOf(choice.group);
    if (!key)
      return from;
    const bool later = conditions.boundLater(choice.group);
    std::vector<State> taking;
    for (auto &state : from) {
      auto &bound = state.bound;
      const auto at = std::lower_bound(
          bound.begin(), bound.end(), *key,
          [](const auto &one, uint32_t k) { return one.first < k; });
      const bool held = at != bound.end() && at->first == *key;
      if (held &&
          !std::binary_search(at->second.begin(), at->second.end(), chosen))
        continue;
      if (held && !later)
        bound.erase(at);
      else if (held)
        at->second = {chosen};
      else if (later)
        bound.insert(at, {*key, {chosen}});
      taking.push_back(std::move(state));
    }
    return taking;
  }

  // Every state in the arm has entered it. The entry states of the choice are
  // not tagged: they stand for the arms not taken.
  void enterArm(Choice &choice, size_t directive, size_t first) {
    const auto hash = tokens[directive].physicalStart;
    const auto fileArm = std::lower_bound(
        result.arms.begin(), result.arms.end(), hash,
        [](const ConditionalArm &arm, size_t start) { return arm.hash < start; });
    states = choosing(choice, std::move(states),
                      static_cast<uint32_t>(choice.armIds.size()));
    choice.arm = arms.size();
    choice.armIds.push_back(choice.arm);
    arms.push_back({first, std::numeric_limits<size_t>::max(),
                    static_cast<size_t>(fileArm - result.arms.begin())});
    for (auto &state : states)
      state.fact = addFact(FactKind::Arm, state.fact, kNoFact, choice.arm, 0);
  }

  // The states that skip every arm of a group without an `#else`.
  std::vector<State> notTaken(const Choice &choice) {
    auto skipped = choosing(choice, choice.entry,
                            static_cast<uint32_t>(choice.armIds.size()));
    for (auto &state : skipped)
      for (const auto arm : choice.armIds)
        state.fact = addFact(FactKind::NotArm, state.fact, kNoFact, arm, 0);
    return skipped;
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
          if (Declaration(tokens, prefix).definitionCandidate()) {
            exit.header = std::move(prefix);
            exit.parameterFork = true;
          }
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
    dropImpossible(i);
    std::optional<size_t> opened;
    std::optional<size_t> openedHeadless;
    // A top-level `{` is a body in the states that have no frame open and a
    // block in the others (ADR-025 R2: those are combinations that stay or
    // are dropped at the end of the file, not roles to compare). An
    // initializer is different: whether `{` starts one is decided by the
    // declaration, which the states do not agree on.
    const bool atTopLevel =
        std::none_of(states.begin(), states.end(),
                     [](const State &s) { return s.initializer; });
    if (states.size() == 1) {
      token(states.front(), i, atTopLevel, opened, openedHeadless);
      return;
    }
    std::vector<State> next;
    const bool anyHeadless =
        std::any_of(states.begin(), states.end(), [&](const State &s) {
          return headlessBlock(s, i);
        });
    for (auto &state : states) {
      const bool headed = anyHeadless && !headlessBlock(state, i);
      token(state, i, atTopLevel, opened, openedHeadless);
      if (headed)
        state.fact = addFact(FactKind::Head, state.fact, kNoFact, i, 0);
      addState(next, std::move(state));
    }
    states = std::move(next);
  }

  // A `{` at the top level with no head before it.
  bool headlessBlock(const State &state, size_t i) const {
    return tokens[i].kind == tok::l_brace && state.frames.empty() &&
           state.header.empty() && !state.initializer;
  }

  // ADR-025 R2: `}`, `)` or `]` that no frame of the state opened, or that
  // another kind of frame is open for, cannot occur in a translation unit that
  // some combination of arms makes. The one `}` a linkage block's `{` is
  // paired with is not a stray (R1).
  bool impossible(const State &state, size_t i) {
    const auto kind = tokens[i].kind;
    if (kind != tok::r_brace && kind != tok::r_paren && kind != tok::r_square)
      return false;
    if (state.frames.empty())
      return !(kind == tok::r_brace && closesLinkage(i));
    return state.frames.back().closing != kind;
  }

  // The states that cannot continue are dropped when others of the same arm
  // can; their arms are only reported later if no state that stays has
  // entered them. When no state of the arm can, the scan is as it always was
  // (the stray token is reported and skipped): the arms not taken are not
  // evidence about the tokens of this one.
  void dropImpossible(size_t i) {
    const auto kind = tokens[i].kind;
    if ((kind != tok::r_brace && kind != tok::r_paren &&
         kind != tok::r_square) ||
        !std::any_of(states.begin(), states.end(),
                     [&](const State &s) { return impossible(s, i); }))
      return;
    const auto stays = [&](const State &s) { return !impossible(s, i); };
    if (std::none_of(states.begin(), states.end(), stays))
      return;
    std::vector<State> kept;
    for (auto &state : states) {
      if (stays(state))
        kept.push_back(std::move(state));
      else
        droppedFacts.push_back(state.fact);
    }
    states = std::move(kept);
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
             std::optional<size_t> &opened,
             std::optional<size_t> &openedHeadless) {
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
      if (kind == tok::r_brace && closesLinkage(i)) {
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
      } else if (kind == tok::l_brace &&
                 declaration.linkageSpecification()) {
        // `extern "C" {` is not a function body (ADR-025 R1): the block is
        // transparent and what is inside is at the top level.
        linkageOpens.insert(i);
        state.resetHeader();
        return;
      } else if (headlessBlock(state, i)) {
        brace = Role::FunctionBody;
        if (!openedHeadless) {
          openedHeadless = candidates.size();
          candidates.push_back({i, i, /*headless=*/true});
        }
        state.body = openedHeadless;
      } else if (kind == tok::l_brace && !declaration.aggregateBody()) {
        brace = Role::FunctionBody;
        beginBody(state, i, atTopLevel && declaration.definitionCandidate(),
                  opened);
      } else {
        brace = Role::Aggregate;
        if (state.header.empty())
          state.headerPath = path;
        state.header.push_back(i);
        state.brokenHeader |= !atTopLevel;
      }
    } else {
      brace = innerBrace(state);
      if (!state.body && !state.initializer &&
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
          state.brokenHeader = true;
        return;
      }
      state.frames.pop_back();
      state.context = !state.frames.empty() && kind == tok::r_paren &&
                              frame.role != Role::ControlCondition
                          ? OpenerContext::AfterParen
                          : OpenerContext::Plain;
      if (frame.role == Role::FunctionBody) {
        // The pair (`{`, this `}`) is one source function if the state stays
        // (ADR-025 R2); its path is the one of the `}`.
        closePaths.try_emplace(i, path);
        state.fact = addFact(FactKind::Close, state.fact, kNoFact, *state.body, i);
        state.body.reset();
      }
    } else if (!state.frames.empty()) {
      state.context = afterToken(state, sourceToken);
    }
  }

  // ADR-025 R1: no frame is open, so a `}` here can only close a linkage
  // block, whose `{` may be in a conditional arm this state did not take
  // (`#ifdef __cplusplus`); the block is therefore not counted per state. Each
  // `{` of a linkage block is closed by at most one `}` position: a position
  // that closed one before closes it again for the other states, and any further
  // `}` is a stray closer.
  bool closesLinkage(size_t i) {
    if (linkageCloses.count(i) == 0 && linkageCloses.size() >= linkageOpens.size())
      return false;
    linkageCloses.insert(i);
    return true;
  }

  // ADR-001 (kept by ADR-025 R3): `longer` is `shorter` preceded only by plain
  // identifiers (no parentheses or symbols, not specifiers), e.g. a macro word
  // that closes a preceding construct. The rest of the head is identical.
  bool leadingWords(const Header &longer, const Header &shorter) const {
    if (longer.size() <= shorter.size())
      return false;
    const size_t extra = longer.size() - shorter.size();
    for (size_t i = 0; i < extra; ++i)
      if (!isName(tokens[longer[i]]))
        return false;
    for (size_t i = 0; i < shorter.size(); ++i) {
      const auto &a = tokens[longer[extra + i]];
      const auto &b = tokens[shorter[i]];
      if (a.kind != b.kind || a.spelling != b.spelling)
        return false;
    }
    return true;
  }

  // The heads differ only by leading words that sit in a conditional group
  // closed before the rest of the head, and the rest is the same in every
  // arm: the function starts at the common head (ADR-001, ADR-025 R3).
  std::optional<size_t> commonHead(const Candidate &body) const {
    if (body.heads.size() < 2 || body.parameterFork)
      return std::nullopt;
    for (size_t base = 0; base < body.heads.size(); ++base) {
      if (body.headSpread[base])
        continue;
      bool all = true;
      for (size_t other = 0; other < body.heads.size() && all; ++other)
        all = other == base ||
              (body.headSpread[other] &&
               leadingWords(body.heads[other], body.heads[base]));
      if (all)
        return base;
    }
    return std::nullopt;
  }

  // ADR-025 R3: the heads that meet at one `{` are one function. It starts at
  // the first token of any head; its name is the heads' name when they agree;
  // its parameters are known when every head has the same list and no
  // conditional group is inside it; its signature is the tokens of all the
  // heads, without directives, in order of appearance.
  // The exception of ADR-001 comes first: see `commonHead`.
  void describe(Candidate &body) {
    if (body.described)
      return;
    body.described = true;
    if (const auto common = commonHead(body)) {
      const Header head = body.heads[*common];
      body.heads = {head};
      body.start = head.front();
      body.spread = false;
    }
    std::sort(body.heads.begin(), body.heads.end());
    struct Found {
      size_t nameToken;
      int64_t parameters;
      std::string list;
    };
    std::vector<Found> found;
    for (const auto &header : body.heads) {
      const Declaration declaration(tokens, header);
      const auto name = declaration.supportedName();
      if (!name) {
        // One head that is not a supported definition head stays an
        // unsupported declarator; among several, no head can be preferred.
        if (body.heads.size() > 1)
          body.ambiguous = true;
        return;
      }
      found.push_back({header[*name], declaration.parameterCount(*name),
                       declaration.parameterList(*name)});
    }
    body.nameToken = found.front().nameToken;
    for (const auto &each : found) {
      body.headNames.push_back(each.nameToken);
      const auto name = tokens[each.nameToken].spelling.str();
      if (std::find(body.names.begin(), body.names.end(), name) ==
          body.names.end())
        body.names.push_back(name);
    }
    const bool sameList = std::all_of(
        found.begin(), found.end(),
        [&](const Found &each) { return each.list == found.front().list; });
    if (sameList && !body.parameterFork)
      body.parameters = found.front().parameters;
    std::vector<size_t> signature;
    for (const auto &header : body.heads)
      signature.insert(signature.end(), header.begin(), header.end());
    if (body.parameterFork || body.spread || body.heads.size() > 1) {
      // A head over several arms is kept as one state (and one header) per
      // spelling, so the tokens of every arm are those of the range.
      for (size_t i = body.start; i < body.open;) {
        if (const auto pp = directiveAt(tokens.drop_front(i)))
          i += pp->tokens.size();
        else
          signature.push_back(i++);
      }
    }
    std::sort(signature.begin(), signature.end());
    signature.erase(std::unique(signature.begin(), signature.end()),
                    signature.end());
    for (const auto token : signature) {
      if (!body.signature.empty())
        body.signature += ' ';
      body.signature += tokens[token].spelling.str();
    }
  }

  void beginBody(State &state, size_t open, bool unambiguousShape,
                 std::optional<size_t> &opened) {
    const auto start = state.header.front();
    // A head that begins in another arm than the one that holds its end is
    // only proven when it is a supported definition head by itself.
    const bool split = state.splitHeader || state.headerPath != path;
    const bool unsure =
        !unambiguousShape || state.brokenHeader ||
        (split && !Declaration(tokens, state.header).supportedName());
    if (!opened) {
      opened = candidates.size();
      candidates.push_back({start, open});
    }
    auto &body = candidates[*opened];
    body.start = std::min(body.start, start);
    body.ambiguous |= unsure;
    body.parameterFork |= state.parameterFork;
    body.spread |= split;
    const auto known =
        std::find(body.heads.begin(), body.heads.end(), state.header);
    if (known == body.heads.end()) {
      body.heads.push_back(state.header);
      body.headSpread.push_back(split);
    } else {
      const auto at = known - body.heads.begin();
      body.headSpread[at] = body.headSpread[at] || split;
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
    noteLoss(start, BoundaryLoss::StateLimit);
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

  // Keep the reason of the first loss in source order.
  void noteLoss(size_t start, BoundaryLoss kind) {
    if (result.boundaries == BoundaryLoss::None || start < lossStart) {
      result.boundaries = kind;
      lossStart = start;
    }
  }

  void ambiguous(size_t start, size_t end) {
    noteLoss(start, BoundaryLoss::Ambiguous);
    result.diagnostics.push_back(
        {"ambiguous_source_range",
         "Cannot establish a unique source function boundary",
         range(start, end)});
  }

  // The end of the file closes no frame: a state with one still open is not
  // a translation unit (ADR-025 R2) when another state has none open.
  void endOfFile() {
    const auto open = [](const State &s) { return !s.frames.empty(); };
    if (std::any_of(states.begin(), states.end(), open) &&
        !std::all_of(states.begin(), states.end(), open)) {
      std::vector<State> kept;
      for (auto &state : states) {
        if (open(state))
          droppedFacts.push_back(state.fact);
        else
          kept.push_back(std::move(state));
      }
      states = std::move(kept);
    }
    for (const auto &state : states) {
      if (state.body) {
        auto &body = candidates[*state.body];
        if (!body.reported && !body.omitted)
          ambiguous(body.start, tokens.size() - 1);
        body.reported = true;
      } else if (Declaration(tokens, state.header).definitionCandidate()) {
        ambiguous(state.header.front(), tokens.size() - 1);
      }
    }
  }

  // What the states that stayed have done: the pairs they closed, the arms
  // they entered. Arms that only dropped states entered are reported.
  void resolve() {
    std::vector<char> stays(facts.size(), 0);
    std::vector<char> covered(arms.size(), 0);
    std::vector<uint32_t> work;
    const auto reach = [&](std::vector<char> &seen, uint32_t root,
                           const auto &visit) {
      work.push_back(root);
      while (!work.empty()) {
        const auto node = work.back();
        work.pop_back();
        if (node == kNoFact || seen[node] || stays[node])
          continue;
        seen[node] = 1;
        const auto &fact = facts[node];
        visit(node, fact);
        work.push_back(fact.parent[0]);
        work.push_back(fact.parent[1]);
      }
    };
    closes.assign(candidates.size(), {});
    const auto stay = [&](uint32_t root) {
      reach(stays, root, [&](uint32_t node, const Fact &fact) {
        if (fact.kind == FactKind::Close) {
          closes[fact.a].push_back(fact.b);
          closeNodes[{fact.a, fact.b}].push_back(node);
        } else if (fact.kind == FactKind::Arm) {
          covered[fact.a] = 1;
        } else if (fact.kind == FactKind::Head) {
          headed.insert(fact.a);
        }
      });
    };
    for (const auto &state : states)
      stay(state.fact);
    // Arms and pairs of the groups still open when the scan stopped.
    for (const auto &choice : choices)
      for (const auto *group : {&choice.entry, &choice.exits})
        for (const auto &state : *group)
          stay(state.fact);
    for (auto &list : closes) {
      std::sort(list.begin(), list.end());
      list.erase(std::unique(list.begin(), list.end()), list.end());
    }

    std::vector<char> seen(facts.size(), 0);
    std::vector<char> entered(arms.size(), 0);
    for (const auto root : droppedFacts)
      reach(seen, root, [&](uint32_t, const Fact &fact) {
        if (fact.kind == FactKind::Arm)
          entered[fact.a] = 1;
      });
    std::vector<size_t> lost;
    for (size_t arm = 0; arm < arms.size(); ++arm) {
      arms[arm].end = std::min(arms[arm].end, tokens.size());
      if (entered[arm] && !covered[arm] && arms[arm].first < arms[arm].end)
        lost.push_back(arm);
    }
    std::sort(lost.begin(), lost.end(), [&](size_t a, size_t b) {
      return arms[a].first < arms[b].first;
    });
    size_t reported = 0;
    for (const auto arm : lost) {
      if (arms[arm].first < reported)
        continue; // inside an arm already reported
      ambiguous(arms[arm].first, arms[arm].end - 1);
      reported = arms[arm].end;
    }
  }

  uint32_t addCondition(PairCondition condition) {
    result.pairConditions.push_back(condition);
    return static_cast<uint32_t>(result.pairConditions.size() - 1);
  }

  // The arms each pair needs (ADR-025 R2), from the facts of the states that
  // stayed: the arms its combinations entered, the arms of a group they took
  // none of, and the union of the combinations that form the same pair. Only
  // what the pairs use is kept.
  void buildConditions() {
    std::vector<char> used(facts.size(), 0);
    std::vector<uint32_t> work;
    for (const auto &[pair, nodes] : closeNodes)
      work.insert(work.end(), nodes.begin(), nodes.end());
    while (!work.empty()) {
      const auto node = work.back();
      work.pop_back();
      if (node == kNoFact || used[node])
        continue;
      used[node] = 1;
      work.push_back(facts[node].parent[0]);
      work.push_back(facts[node].parent[1]);
    }
    std::vector<uint32_t> mapped(facts.size(), kNoCondition);
    const auto at = [&](uint32_t node) {
      return node == kNoFact ? kNoCondition : mapped[node];
    };
    const auto join = [&](uint32_t a, uint32_t b) {
      if (a == b || b == kNoCondition)
        return a;
      if (a == kNoCondition)
        return b;
      return addCondition({PairConditionKind::Join, a, b, 0});
    };
    for (uint32_t node = 0; node < facts.size(); ++node) {
      if (!used[node])
        continue;
      const auto &fact = facts[node];
      switch (fact.kind) {
      case FactKind::Close:
      case FactKind::Head:
        mapped[node] = at(fact.parent[0]);
        break;
      case FactKind::Arm:
      case FactKind::NotArm:
        mapped[node] = addCondition(
            {fact.kind == FactKind::Arm ? PairConditionKind::Arm
                                        : PairConditionKind::NotArm,
             at(fact.parent[0]), kNoCondition,
             static_cast<uint32_t>(arms[fact.a].fileArm)});
        break;
      case FactKind::Join:
        // One side that always holds makes the union always hold.
        mapped[node] = at(fact.parent[0]) == kNoCondition ||
                               at(fact.parent[1]) == kNoCondition
                           ? kNoCondition
                           : join(at(fact.parent[0]), at(fact.parent[1]));
        break;
      }
    }
    for (const auto &[pair, nodes] : closeNodes) {
      auto condition = at(nodes.front());
      for (size_t i = 1; i < nodes.size() && condition != kNoCondition; ++i)
        condition = at(nodes[i]) == kNoCondition ? kNoCondition
                                                 : join(condition, at(nodes[i]));
      pairConditions[pair] = condition;
    }
  }

  // ADR-025 supplement (Issue #65): S counts the tokens of the arms the pair
  // needs, not every arm of a group the range cuts.
  BranchComplexity complexityOf(size_t open, size_t close,
                                std::uint32_t condition) const {
    const auto range = tokens.slice(open, close - open + 1);
    if (const auto selected = selectPairTokens(range, result, condition))
      return scanBranchComplexity(*selected);
    return scanBranchComplexity(range);
  }

  void unsupported(size_t start, size_t end) {
    noteLoss(start, BoundaryLoss::Unsupported);
    result.diagnostics.push_back(
        {"unsupported_source_function_declarator",
         "Unsupported source function declarator: this function has no "
         "source (S, P) values",
         range(start, end)});
  }

  void finish() {
    resolve();
    buildConditions();
    for (size_t index = 0; index < candidates.size(); ++index) {
      auto &body = candidates[index];
      if (body.omitted)
        continue;
      // ADR-108: a body whose head was not read is reported, unless a state
      // that stays read a head at its `{`.
      if (body.headless) {
        if (!headed.count(body.open))
          for (const size_t close : closes[index])
            unsupported(body.start, close);
        continue;
      }
      describe(body);
      for (const size_t close : closes[index]) {
        if (body.ambiguous) {
          ambiguous(body.start, close);
        } else if (!body.nameToken) {
          unsupported(body.start, close);
        } else {
          std::vector<Position> conditionPath;
          for (size_t arm : closePaths.at(close))
            conditionPath.push_back(tokens[arm].range.start);
          if (body.names.size() > 1) {
            std::string names;
            for (const auto &name : body.names)
              names += (names.empty() ? "" : ", ") + name;
            result.diagnostics.push_back(
                {"function_name_varies",
                 "The heads of this function name it differently: " + names,
                 range(body.start, close)});
          }
          result.functions.push_back(
              {body.names.size() == 1 ? std::optional(body.names.front())
                                      : std::nullopt,
               body.names.size() > 1 ? body.names : std::vector<std::string>{},
               body.signature,
               std::move(conditionPath),
               range(body.start, close),
               {tokens[body.open].range.start, tokens[close].range.start},
               complexityOf(body.open, close, pairConditions.at({index, close})),
               body.parameters,
               {tokens[body.start].physicalStart,
                tokens[*body.nameToken].physicalStart,
                tokens[body.open].physicalStart,
                tokens[close].physicalStart}});
          result.functions.back().condition =
              pairConditions.at({index, close});
          for (const auto name : body.headNames)
            result.functions.back().headNames.push_back(
                tokens[name].physicalStart);
        }
      }
    }
    auto byStart = [](const auto &a, const auto &b) {
      return a.range.start < b.range.start;
    };
    std::stable_sort(result.functions.begin(), result.functions.end(), byStart);
  }

  Tokens tokens;
  SourceIndex &result;
  const Conditions conditions;
  std::vector<State> states{State{}};
  std::vector<Choice> choices;
  std::vector<Candidate> candidates;
  Path path;
  bool limited = false;
  std::vector<Fact> facts;
  std::vector<Arm> arms;
  // The facts of the states that were dropped, and the `}` tokens' paths.
  std::vector<uint32_t> droppedFacts;
  std::map<size_t, Path> closePaths;
  // The `}` tokens that close each candidate in a state that stays.
  std::vector<std::vector<size_t>> closes;
  // The `{` tokens that a state that stays read with a head (ADR-108).
  std::set<size_t> headed;
  // The facts of the states that stayed that close each pair, and the node of
  // `pairConditions` that says which arms form it.
  std::map<std::pair<size_t, size_t>, std::vector<uint32_t>> closeNodes;
  std::map<std::pair<size_t, size_t>, uint32_t> pairConditions;
  // Some `extern "C" {` has been scanned: a later top-level `}` may close it.
  std::set<size_t> linkageOpens;
  std::set<size_t> linkageCloses;
  size_t lossStart = 0;
};

} // namespace

void findFunctions(llvm::ArrayRef<SourceToken> tokens, SourceIndex &result) {
  Scanner(tokens, result).run();
}

} // namespace lcm
