#include "source_index/source_complexity.h"

#include "llvm/ADT/StringSwitch.h"

#include <algorithm>
#include <cassert>
#include <utility>

namespace lcm {
namespace {

namespace tok = clang::tok;
using Tokens = llvm::ArrayRef<SourceToken>;

constexpr size_t kStateLimit = 64;
constexpr size_t kFrameLimit = 16384;

// Roles are compared even for non-points. In particular, an absent point
// cannot conceal a change from a do tail to a standalone loop or vice versa.
enum class Role {
  None,
  If,
  For,
  While,
  Do,
  Case,
  Default,
  Ternary,
  And,
  Or,
  Return,
  DoTail,
  LabelAddress,
  GenericDefault,
  UnownedLabel
};

enum class Kind {
  Block,
  Statement,
  // A control structure's body is a persistent frame so that the nesting
  // depth is a pure function of the frame stack (dedup then stays exact).
  MaybeElse,
  ElseBody,
  LoopBody,
  SwitchBody,
  DoBody,
  DoSemi,
  LabelColon,
  LabelOrExpr,
  GotoTarget,
  Semicolon,
  OpenHeader,
  DeclSpec,
  DeclPointer,
  DeclName,
  DeclInit,
  DeclDone,
  GenericOpen,
  GenericType,
  GenericColon,
  Expr
};

enum class End {
  Semi,
  Return,
  Condition,
  DoCondition,
  ForInit,
  ForTest,
  ForStep,
  Case,
  Group,
  Call,
  Subscript,
  Initializer,
  DeclValue,
  GenericControl,
  GenericValue
};

enum class Expect {
  Start,
  Child,
  Operand,
  Value,
  SingleName,
  MaybeCast,
  LabelTarget,
  Member,
  SizeOperand,
  TypeName,
  CastOperand,
  MissingMiddle,
  String
};

// An Expr tracks only local delimiter, ternary and operand evidence. It is
// not an AST, a precedence evaluator or a C type/name environment.
struct Frame {
  Kind kind;
  End end = End::Semi;
  Expect expect = Expect::Start;
  size_t questions = 0;
  bool flag = false;
  bool typeSeen = false;

  bool operator==(const Frame &b) const {
    return kind == b.kind && end == b.end && expect == b.expect &&
           questions == b.questions && flag == b.flag && typeSeen == b.typeSeen;
  }
};

using State = std::vector<Frame>;
using States = std::vector<State>;

struct Choice {
  States entry;
  States exits;
  bool hasElse = false;
};

bool typeWord(llvm::StringRef word) {
  return llvm::StringSwitch<bool>(word)
      .Cases("void", "char", "short", "int", "long", "float", "double", true)
      .Cases("signed", "unsigned", "_Bool", "_Complex", "__int128", true)
      .Default(false);
}

bool qualifier(llvm::StringRef word) {
  return word == "const" || word == "volatile" || word == "restrict";
}

bool declWord(llvm::StringRef word) {
  return llvm::StringSwitch<bool>(word)
      .Cases("auto", "static", "extern", "register", "_Thread_local", true)
      .Default(false);
}

bool name(const SourceToken &token) {
  if (token.kind != tok::raw_identifier || typeWord(token.spelling) ||
      qualifier(token.spelling) || declWord(token.spelling))
    return false;
  return !llvm::StringSwitch<bool>(token.spelling)
              .Cases("if", "else", "for", "while", "do", "switch", "case",
                     "default", true)
              .Cases("return", "goto", "break", "continue", "sizeof",
                     "_Alignof", true)
              .Cases("_Generic", "struct", "union", "enum", "typedef",
                     "_Atomic", true)
              .Cases("inline", "_Noreturn", "_Static_assert", "_Alignas", true)
              .Cases("asm", "__asm__", "__asm", "__attribute__", "__attribute",
                     true)
              // Unsupported GNU syntax is not an ordinary identifier. In
              // particular __extension__ must not supply a left operand.
              .Cases("__typeof__", "__typeof", "typeof", "__label__",
                     "__extension__", true)
              .Default(false);
}

bool stringLiteral(tok::TokenKind kind) {
  switch (kind) {
  case tok::string_literal:
  case tok::wide_string_literal:
  case tok::utf8_string_literal:
  case tok::utf16_string_literal:
  case tok::utf32_string_literal:
    return true;
  default:
    return false;
  }
}

bool literal(tok::TokenKind kind) {
  switch (kind) {
  case tok::numeric_constant:
  case tok::char_constant:
  case tok::wide_char_constant:
  case tok::utf8_char_constant:
  case tok::utf16_char_constant:
  case tok::utf32_char_constant:
    return true;
  default:
    return false;
  }
}

bool operandDone(Expect expect) {
  return expect == Expect::Value || expect == Expect::SingleName ||
         expect == Expect::MaybeCast || expect == Expect::String;
}

bool binary(tok::TokenKind kind) {
  switch (kind) {
  case tok::plus:
  case tok::minus:
  case tok::star:
  case tok::slash:
  case tok::percent:
  case tok::amp:
  case tok::pipe:
  case tok::caret:
  case tok::less:
  case tok::greater:
  case tok::lessless:
  case tok::greatergreater:
  case tok::lessequal:
  case tok::greaterequal:
  case tok::equalequal:
  case tok::exclaimequal:
  case tok::equal:
  case tok::plusequal:
  case tok::minusequal:
  case tok::starequal:
  case tok::slashequal:
  case tok::percentequal:
  case tok::ampequal:
  case tok::pipeequal:
  case tok::caretequal:
  case tok::lesslessequal:
  case tok::greatergreaterequal:
    return true;
  default:
    return false;
  }
}

class Scanner {
public:
  explicit Scanner(Tokens tokens) : tokens(tokens) {}

  BranchComplexity run() {
    active = {{Frame{Kind::Block}}};
    held = 1;
    for (size_t i = 1; i < tokens.size();) {
      const auto &token = tokens[i];
      current = token.range;
      if (const auto pp = directiveAt(tokens.drop_front(i))) {
        current = pp->range();
        if (!directive(pp->kind))
          return failed();
        i += pp->tokens.size();
        continue;
      }
      std::optional<Role> agreed;
      bool unproven = false;
      for (auto &state : active) {
        Role role = Role::None;
        if (!step(state, token, role)) {
          if (failure == ComplexityFailureKind::FrameLimit)
            return failed();
          unproven = true;
          if (role == Role::None)
            continue;
        }
        if (agreed && *agreed != role) {
          fail(ComplexityFailureKind::VaryingRole);
          return failed();
        }
        agreed = role;
      }
      if (unproven)
        return failed();
      if (agreed)
        count(*agreed);
      for (size_t j = 0; j < active.size(); ++j) {
        for (size_t k = j + 1; k < active.size();) {
          if (active[j] == active[k]) {
            held -= slots(active[k]);
            active.erase(active.begin() + k);
          } else {
            ++k;
          }
        }
      }
      ++i;
    }
    if (!choices.empty() ||
        std::any_of(active.begin(), active.end(),
                    [](const State &state) { return !state.empty(); }))
      return failed();
    BranchComplexity result;
    result.value = 1 + counts.branches + counts.loops + counts.conditions;
    result.branches = counts.branches;
    result.loops = counts.loops;
    result.conditions = counts.conditions;
    result.returns = counts.returns;
    result.nesting = counts.nesting;
    return result;
  }

private:
  struct Counts {
    int64_t branches = 0;
    int64_t loops = 0;
    int64_t conditions = 0;
    int64_t returns = 0;
    int64_t nesting = 0;
  };

  // Each role is a distinct textual occurrence: tokens at which several
  // states agree are counted once (ADR-001).
  void count(Role role) {
    switch (role) {
    case Role::If:
    case Role::Case:
    case Role::Default:
    case Role::Ternary:
      ++counts.branches;
      break;
    case Role::For:
    case Role::While:
    case Role::Do:
      ++counts.loops;
      break;
    case Role::And:
    case Role::Or:
      ++counts.conditions;
      break;
    case Role::Return:
      ++counts.returns;
      break;
    default:
      break;
    }
  }

  // Depth of a control structure that starts at the top Statement frame:
  // 1 + the control bodies enclosing it. An `else if` is not enclosed by the
  // else of the `if` it continues.
  void structureStarts(const State &state) {
    int64_t depth = 1;
    for (const auto &f : state)
      if (f.kind == Kind::MaybeElse || f.kind == Kind::ElseBody ||
          f.kind == Kind::LoopBody || f.kind == Kind::SwitchBody ||
          f.kind == Kind::DoBody)
        ++depth;
    counts.nesting = std::max(counts.nesting, depth);
  }

  BranchComplexity failed() const {
    return {std::nullopt, ComplexityFailure{failure, current}};
  }

  bool fail(ComplexityFailureKind reason) {
    failure = reason;
    return false;
  }

  // One slot per stored frame in every active/saved/exit state (a frame
  // copied to another state is another slot), plus one per open choice.
  // Unmatched ternaries also consume a slot each. Moving a state transfers
  // its slots; popping it or dropping an equivalent state releases them.
  bool reserve(size_t slots) {
    if (slots > kFrameLimit - held)
      return fail(ComplexityFailureKind::FrameLimit);
    held += slots;
    return true;
  }

  static size_t slots(const State &state) {
    size_t result = state.size();
    for (const auto &f : state)
      result += f.questions;
    return result;
  }

  bool push(State &state, Frame frame) {
    if (!reserve(1))
      return false;
    state.push_back(frame);
    return true;
  }

  bool pushOperand(State &state, Frame child) {
    assert(state.back().kind == Kind::Expr);
    // The child is already specialized for its role (call/group, sizeof,
    // etc.). Every successful close overwrites the parent's expectation,
    // so do not distinguish suspended parents by that dead information.
    state.back().expect = Expect::Child;
    return push(state, child);
  }

  static void acceptOperand(State &state, Expect result) {
    assert(state.back().kind == Kind::Expr &&
           state.back().expect == Expect::Child);
    state.back().expect = result;
  }

  void pop(State &state) {
    held -= 1 + state.back().questions;
    state.pop_back();
  }

  bool copy(States &dest, const States &src) {
    assert(dest.empty());
    for (const auto &state : src) {
      if (!reserve(slots(state)))
        return false;
      dest.push_back(state);
    }
    return true;
  }

  bool merge(States &dest, States &src) {
    for (auto &state : src) {
      if (std::find(dest.begin(), dest.end(), state) != dest.end()) {
        held -= slots(state);
      } else {
        if (dest.size() == kStateLimit)
          return fail(ComplexityFailureKind::StateLimit);
        dest.push_back(std::move(state));
      }
    }
    src.clear();
    return true;
  }

  bool directive(DirectiveKind kind) {
    switch (kind) {
    case DirectiveKind::If:
    case DirectiveKind::Ifdef:
    case DirectiveKind::Ifndef:
      if (!reserve(1))
        return false;
      choices.emplace_back();
      return copy(choices.back().entry, active);
    case DirectiveKind::Elif:
    case DirectiveKind::Else:
    case DirectiveKind::Endif: {
      if (choices.empty())
        return false;
      auto &choice = choices.back();
      if (kind != DirectiveKind::Endif && choice.hasElse)
        return false;
      if (!merge(choice.exits, active))
        return false;
      if (kind != DirectiveKind::Endif) {
        choice.hasElse = kind == DirectiveKind::Else;
        return copy(active, choice.entry);
      }
      if (!choice.hasElse) {
        if (!merge(choice.exits, choice.entry))
          return false;
      } else {
        for (const auto &state : choice.entry)
          held -= slots(state);
      }
      active = std::move(choice.exits);
      choices.pop_back();
      --held;
      return true;
    }
    case DirectiveKind::UnsupportedConditional:
      return false;
    case DirectiveKind::Other:
      return true;
    }
    return false;
  }

  bool step(State &state, const SourceToken &token, Role &role);
  bool expression(State &state, const SourceToken &token, Role &role);
  bool declarationEnd(State &state, tok::TokenKind kind);
  bool startExpr(State &state, End end) {
    return push(state, {Kind::Expr, end});
  }
  bool hasSwitch(const State &state) const {
    return std::any_of(state.rbegin(), state.rend(), [](const Frame &f) {
      // This is only queried at statement entry, never inside a header.
      return f.kind == Kind::SwitchBody;
    });
  }

  Tokens tokens;
  States active;
  std::vector<Choice> choices;
  Counts counts;
  size_t held = 0;
  SourceRange current{};
  ComplexityFailureKind failure = ComplexityFailureKind::UnprovenSyntax;
};

bool Scanner::declarationEnd(State &state, tok::TokenKind kind) {
  const auto end = state.back().end;
  if (kind == tok::comma) {
    state.back() = {Kind::DeclPointer, end};
    return true;
  }
  if (kind != tok::semi)
    return false;
  pop(state);
  return end != End::ForInit || startExpr(state, End::ForTest);
}

bool Scanner::step(State &state, const SourceToken &token, Role &role) {
  const auto kind = token.kind;
  const auto word = token.spelling;
  // A completed child statement may complete several enclosing statements.
  // Reconsider the same token iteratively (not via input-dependent recursion).
  while (!state.empty()) {
    auto &frame = state.back();
    switch (frame.kind) {
    case Kind::Block:
      if (kind == tok::r_brace) {
        pop(state);
        return true;
      }
      if (!push(state, {Kind::Statement}))
        return false;
      state.back().flag = true; // declarations are allowed as block items only
      continue;
    case Kind::Statement:
      if (kind == tok::l_brace) {
        frame = {Kind::Block};
        return true;
      }
      if (kind == tok::semi) {
        pop(state);
        return true;
      }
      if (word == "if" || word == "for" || word == "while" ||
          word == "switch" || word == "do") {
        if (word == "if" && state.size() >= 2 &&
            state[state.size() - 2].kind == Kind::ElseBody) {
          // `else if` continues the chain at the same depth: the else is
          // not a body enclosing the if. Restart on the same token.
          state[state.size() - 2] = state.back();
          state.pop_back();
          --held;
          continue;
        }
        structureStarts(state);
        if (word == "do") {
          role = Role::Do;
          frame = {Kind::DoBody};
          return push(state, {Kind::Statement});
        }
        if (word == "switch" || word == "if") {
          frame = {word == "switch" ? Kind::SwitchBody : Kind::MaybeElse};
          if (word == "if")
            role = Role::If;
          return push(state, {Kind::OpenHeader, End::Condition});
        }
        role = word == "for" ? Role::For : Role::While;
        frame = {Kind::LoopBody};
        return push(state, {Kind::OpenHeader, role == Role::For
                                                  ? End::ForInit
                                                  : End::Condition});
      }
      if (word == "case" || word == "default") {
        if (!hasSwitch(state)) {
          role = Role::UnownedLabel;
          return false;
        }
        if (word == "case") {
          role = Role::Case;
          frame = {Kind::Expr, End::Case};
        } else {
          role = Role::Default;
          frame = {Kind::LabelColon};
        }
        return true;
      }
      if (word == "return") {
        role = Role::Return;
        frame = {Kind::Expr, End::Return};
        return true;
      }
      if (word == "goto") {
        frame = {Kind::GotoTarget};
        return true;
      }
      if (word == "break" || word == "continue") {
        frame = {Kind::Semicolon};
        return true;
      }
      if (frame.flag && (typeWord(word) || qualifier(word) || declWord(word))) {
        frame = {Kind::DeclSpec, End::Semi};
        continue;
      }
      if (name(token)) {
        frame = {Kind::LabelOrExpr};
        return true;
      }
      frame = {Kind::Expr, End::Semi};
      continue;
    case Kind::LabelOrExpr:
      if (kind == tok::colon) {
        frame = {Kind::Statement};
        return true;
      }
      frame = {Kind::Expr, End::Semi, Expect::Value};
      continue;
    case Kind::OpenHeader:
      if (kind != tok::l_paren)
        return false;
      frame.kind = Kind::Expr;
      return true;
    case Kind::MaybeElse:
      if (word == "else") {
        frame = {Kind::ElseBody};
        return push(state, {Kind::Statement});
      }
      pop(state);
      continue;
    case Kind::ElseBody:
    case Kind::LoopBody:
    case Kind::SwitchBody:
      pop(state);
      continue;
    case Kind::DoBody:
      if (word != "while")
        return false;
      role = Role::DoTail;
      frame = {Kind::DoSemi};
      return push(state, {Kind::OpenHeader, End::DoCondition});
    case Kind::DoSemi:
    case Kind::Semicolon:
      if (kind != tok::semi)
        return false;
      pop(state);
      return true;
    case Kind::GotoTarget:
      if (kind == tok::star) {
        frame = {Kind::Expr, End::Semi};
        return true;
      }
      if (!name(token))
        return false;
      frame = {Kind::Semicolon};
      return true;
    case Kind::DeclSpec:
      if (typeWord(word)) {
        frame.flag = true;
        return true;
      }
      if (qualifier(word) || declWord(word))
        return true;
      if (!frame.flag)
        return false;
      frame = {Kind::DeclPointer, frame.end};
      continue;
    case Kind::DeclPointer:
      if (kind == tok::star) {
        frame.flag = true;
        return true;
      }
      if (frame.flag && qualifier(word))
        return true;
      if (!name(token))
        return false;
      frame = {Kind::DeclName, frame.end};
      return true;
    case Kind::DeclName:
      if (kind == tok::equal) {
        frame.kind = Kind::DeclInit;
        return true;
      }
      return declarationEnd(state, kind);
    case Kind::DeclInit:
      frame.kind = Kind::DeclDone;
      if (kind == tok::l_brace)
        return startExpr(state, End::Initializer);
      if (!startExpr(state, End::DeclValue))
        return false;
      continue;
    case Kind::DeclDone:
      return declarationEnd(state, kind);
    case Kind::GenericOpen:
      if (kind != tok::l_paren)
        return false;
      frame = {Kind::Expr, End::GenericControl};
      return true;
    case Kind::GenericType:
      if (word == "default" && !frame.flag && frame.expect == Expect::Start) {
        role = Role::GenericDefault;
        frame = {Kind::GenericColon};
        return true;
      }
      if (typeWord(word)) {
        frame.flag = true;
        frame.expect = Expect::TypeName;
        return true;
      }
      if (qualifier(word)) {
        frame.expect = Expect::TypeName;
        return true;
      }
      if (kind == tok::star && frame.flag)
        return true;
      if (!frame.flag || kind != tok::colon)
        return false;
      frame = {Kind::Expr, End::GenericValue};
      return true;
    case Kind::LabelColon:
    case Kind::GenericColon:
      if (kind != tok::colon)
        return false;
      frame = frame.kind == Kind::LabelColon
                  ? Frame{Kind::Statement}
                  : Frame{Kind::Expr, End::GenericValue};
      return true;
    case Kind::Expr:
      if (frame.end == End::ForInit && frame.expect == Expect::Start &&
          (typeWord(word) || qualifier(word) || declWord(word))) {
        frame = {Kind::DeclSpec, End::ForInit};
        continue;
      }
      return expression(state, token, role);
    }
  }
  return false;
}

bool Scanner::expression(State &state, const SourceToken &token, Role &role) {
  auto &frame = state.back();
  const auto end = frame.end;
  const auto expect = frame.expect;
  assert(expect != Expect::Child);
  const auto kind = token.kind;
  const auto word = token.spelling;
  const bool done = operandDone(expect);

  if (expect == Expect::LabelTarget || expect == Expect::Member) {
    if (!name(token))
      return false;
    frame.expect = Expect::Value;
    return true;
  }
  if (end == End::Group &&
      (expect == Expect::TypeName ||
       (expect == Expect::Start && (typeWord(word) || qualifier(word))))) {
    if (typeWord(word)) {
      frame.expect = Expect::TypeName;
      // TypeName syntax is only supported when a builtin type is witnessed.
      // The flag remains reserved for the enclosing sizeof-like operator.
      frame.typeSeen = true;
      return true;
    }
    if (qualifier(word) || (kind == tok::star && frame.typeSeen)) {
      frame.expect = Expect::TypeName;
      return true;
    }
    if (kind != tok::r_paren || !frame.typeSeen)
      return false;
    const bool size = frame.flag;
    pop(state);
    acceptOperand(state, size ? Expect::Value : Expect::CastOperand);
    return true;
  }

  if (kind == tok::colon && frame.questions != 0) {
    if (!done && expect != Expect::MissingMiddle)
      return false;
    --frame.questions;
    --held;
    frame.expect = Expect::Operand;
    return true;
  }

  if (frame.questions == 0) {
    if (kind == tok::semi) {
      switch (end) {
      case End::Semi:
      case End::Return:
      case End::ForInit:
      case End::ForTest:
      case End::DeclValue:
        if (!done && !(expect == Expect::Start &&
                       (end == End::Return || end == End::ForInit ||
                        end == End::ForTest)))
          return false;
        pop(state);
        if (end == End::ForInit)
          return startExpr(state, End::ForTest);
        if (end == End::ForTest)
          return startExpr(state, End::ForStep);
        if (end == End::DeclValue)
          return declarationEnd(state, kind);
        return true;
      default:
        return false;
      }
    }
    if (kind == tok::r_paren) {
      if (end == End::Condition || end == End::DoCondition ||
          end == End::ForStep) {
        if (!done && !(end == End::ForStep && expect == Expect::Start))
          return false;
        pop(state);
        return end == End::DoCondition || push(state, {Kind::Statement});
      }
      if (end != End::Group && end != End::Call && end != End::GenericValue)
        return false;
      if (!done && !(end == End::Call && expect == Expect::Start))
        return false;
      const bool maybeCast =
          end == End::Group && !frame.flag && expect == Expect::SingleName;
      pop(state);
      acceptOperand(state, maybeCast ? Expect::MaybeCast : Expect::Value);
      return true;
    }
    if ((kind == tok::r_square && end == End::Subscript) ||
        (kind == tok::r_brace && end == End::Initializer)) {
      if (!done &&
          !(end == End::Initializer && expect == Expect::Start && frame.flag))
        return false;
      pop(state);
      if (state.back().kind == Kind::Expr)
        acceptOperand(state, Expect::Value);
      return true;
    }
    if (kind == tok::colon && end == End::Case) {
      if (!done)
        return false;
      pop(state);
      return push(state, {Kind::Statement});
    }
    if (kind == tok::comma &&
        (end == End::GenericControl || end == End::GenericValue)) {
      if (!done)
        return false;
      frame = {Kind::GenericType};
      return true;
    }
    if (kind == tok::comma && end == End::DeclValue) {
      if (!done)
        return false;
      pop(state);
      return declarationEnd(state, kind);
    }
  }

  if (kind == tok::ampamp) {
    if (expect == Expect::MaybeCast)
      return false; // `(T) &&label`: requires type-name evidence.
    role = done ? Role::And : Role::LabelAddress;
    frame.expect = done ? Expect::Operand : Expect::LabelTarget;
    return true;
  }
  if (kind == tok::pipepipe || kind == tok::question) {
    if (!done)
      return false;
    if (kind == tok::question) {
      if (!reserve(1))
        return false;
      ++frame.questions;
      frame.expect = Expect::MissingMiddle;
      role = Role::Ternary;
    } else {
      frame.expect = Expect::Operand;
      role = Role::Or;
    }
    return true;
  }
  if (kind == tok::l_paren) {
    Frame group{Kind::Expr, done ? End::Call : End::Group};
    group.flag = expect == Expect::SizeOperand;
    return pushOperand(state, group);
  }
  if (kind == tok::l_square && done)
    return pushOperand(state, {Kind::Expr, End::Subscript});
  if (kind == tok::l_brace) {
    if (expect == Expect::CastOperand ||
        (end == End::Initializer && expect == Expect::Start))
      return pushOperand(state, {Kind::Expr, End::Initializer});
    return false; // e.g. a GNU statement expression requires a statement parser
                  // here.
  }
  if (kind == tok::comma) {
    if (!done || (end == End::Case && frame.questions == 0))
      return false;
    if (end == End::Initializer && frame.questions == 0) {
      frame.expect = Expect::Start;
      frame.flag = true; // trailing comma permitted only after an element
    } else {
      frame.expect = Expect::Operand;
    }
    return true;
  }
  if ((kind == tok::period || kind == tok::arrow) && done) {
    frame.expect = Expect::Member;
    return true;
  }
  if (kind == tok::plusplus || kind == tok::minusminus) {
    if (expect == Expect::MaybeCast)
      return false; // no proof of prefix versus postfix after `(T)`
    frame.expect = done ? Expect::Value : Expect::Operand;
    return true;
  }
  if (done && binary(kind)) {
    frame.expect = Expect::Operand;
    return true;
  }
  if (!done &&
      (kind == tok::plus || kind == tok::minus || kind == tok::amp ||
       kind == tok::star || kind == tok::exclaim || kind == tok::tilde)) {
    frame.expect = Expect::Operand;
    return true;
  }
  if (!done && word == "sizeof") {
    frame.expect = Expect::SizeOperand;
    return true;
  }
  if (!done && word == "_Generic")
    return pushOperand(state, {Kind::GenericOpen});
  if (stringLiteral(kind) && (!done || expect == Expect::String)) {
    frame.expect = Expect::String;
    return true;
  }
  if (!done && (name(token) || literal(kind))) {
    frame.expect = end == End::Group && expect == Expect::Start && name(token)
                       ? Expect::SingleName
                       : Expect::Value;
    return true;
  }
  return false;
}

} // namespace

BranchComplexity scanBranchComplexity(Tokens body) {
  assert(body.size() >= 2 && body.front().kind == tok::l_brace &&
         body.back().kind == tok::r_brace);
  return Scanner(body).run();
}

} // namespace lcm
