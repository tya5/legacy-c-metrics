#include "source_index/source_complexity.h"

#include "llvm/ADT/StringSwitch.h"

#include <algorithm>
#include <cassert>
#include <tuple>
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
  LabelAddress
};

// ADR-018: only control structure is proven. Every other statement is an
// opaque Run up to its `;`, and every balanced delimiter inside it a Group.
enum class Kind {
  Block,
  Statement,
  // A control structure's body is a persistent frame so that the nesting
  // depth is a pure function of the frame stack (dedup then stays exact).
  MaybeElse,
  // The block after `NAME(args)`: a compound statement that no `if` owns,
  // but a following `else` still attaches to it. It adds no nesting.
  MacroBlock,
  ElseBody,
  LoopBody,
  SwitchBody,
  DoBody,
  DoSemi,
  LabelColon,
  LabelOrRun,
  OpenHeader,
  Run,
  Group
};

enum class End {
  // A Run ends at its own delimiter; a Group at its closing delimiter.
  Semi,
  Case,
  Condition,
  ForHeader,
  DoCondition,
  Paren,
  Square,
  Brace
};

// What the previous token of a Run or Group was. This is the only evidence
// used to tell `&&` from a GNU label address `&&label`: it is not an
// expression grammar.
enum class Expect {
  Start,
  Operator,
  Value,
  // The group so far holds one plain identifier: `(x)`, a cast or a group.
  SingleName,
  // A closed `(name)`: a cast followed by `&&label` or a binary `&&`.
  MaybeCast,
  SizeOperand,
  // Only builtin type words so far inside `(`: a cast or `sizeof (type)`.
  TypeName
};

// ADR-030: the first clause of a `for` header is a declaration (one statement)
// or an expression (none). Only the first tokens are evidence: a type word, a
// name followed by a name, or a name followed by `*`s and a name.
enum class ForInit : uint8_t {
  Start,
  Name,
  Pointer,
  Declaration,
  Done
};

// A statement that starts with a name and a balanced `( ... )`. A `{` right
// after it is a block that follows a macro call (ADR-018): nothing but a
// macro can be written that way.
enum class Head : uint8_t { None, Name, Open, Closed };

// ADR-039: the last `&&` or `||` of the complete expression a Run holds. A
// sequence of the same operator is one point; each change of operator is one
// more.
enum class Logical : uint8_t { None, And, Or };

struct Frame {
  Kind kind;
  End end = End::Semi;
  Expect expect = Expect::Start;
  size_t questions = 0;
  // Group: a call or the operand of `sizeof`, so closing it never yields a
  // cast evidence.
  bool flag = false;
  bool typeSeen = false;
  ForInit forInit = ForInit::Done;
  // Statement-level Run only: how much of `NAME ( ... )` has been seen.
  Head head = Head::None;
  // Run only: the last logical operator of its complete expression.
  Logical last = Logical::None;
  // ElseBody only, until its body starts: the token index of the `else`.
  uint32_t elseAt = 0;

  bool operator==(const Frame &b) const {
    return kind == b.kind && end == b.end && expect == b.expect &&
           questions == b.questions && flag == b.flag &&
           typeSeen == b.typeSeen && forInit == b.forInit && head == b.head &&
           last == b.last && elseAt == b.elseAt;
  }
};

// What one combination of arms read, for the values that may differ between
// combinations (ADR-018): only the combinations that remain at the last `}`
// decide them.
enum class Read : uint8_t {
  Nothing, // a join of two histories
  Arm,     // `at` is the arm (numbered in reading order) that it entered
  Statement,
  Continuation, // a `return`, `break`, `continue` or `goto`
  Structure, // `value` is the depth of the control structure starting here
  Else,      // an `else` that does not continue into an `if`
  Operator   // `value` is the COGNITIVE_COMPLEXITY of an `&&` or `||`
};

struct Reading {
  Read kind = Read::Nothing;
  uint32_t at = 0; // the token index; the arm number for `Arm`
  uint32_t value = 0;
};

// Histories are shared: a node adds a reading to `first`, or joins the
// histories of two combinations that reached equal states. Node 0 is empty.
struct Node {
  uint32_t first = 0;
  uint32_t second = 0;
  Reading reading;
};

struct State : std::vector<Frame> {
  using std::vector<Frame>::vector;
  uint32_t history = 0;
};
using States = std::vector<State>;

struct Choice {
  States entry;
  States exits;
  bool hasElse = false;
  uint32_t arm = 0;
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

bool declarationWord(llvm::StringRef word) {
  return typeWord(word) || qualifier(word) ||
         llvm::StringSwitch<bool>(word)
             .Cases("struct", "union", "enum", "static", "register", true)
             .Cases("auto", "extern", "_Atomic", "typeof", "__typeof__", true)
             .Case("__typeof", true)
             .Default(false);
}

bool controlWord(llvm::StringRef word) {
  return llvm::StringSwitch<bool>(word)
      .Cases("if", "else", "for", "while", "do", "switch", "case", true)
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
         expect == Expect::MaybeCast;
}

tok::TokenKind closerOf(End end) {
  return end == End::Paren    ? tok::r_paren
         : end == End::Square ? tok::r_square
                              : tok::r_brace;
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
      for (const auto &choice : choices)
        armHasTokens[choice.arm] = true;
      tokenAt = static_cast<uint32_t>(i);
      // Every remaining combination passes through the only state outside all
      // conditionals, so its readings count at once.
      const bool only = choices.empty() && active.size() == 1;
      std::optional<Role> agreed;
      bool unproven = false;
      std::vector<size_t> dead;
      for (size_t at = 0; at < active.size(); ++at) {
        auto &state = active[at];
        Role role = Role::None;
        bool statement = false;
        deadState = false;
        readings.clear();
        if (!step(state, token, role, statement)) {
          if (failure == ComplexityFailureKind::FrameLimit)
            return failed();
          if (deadState) {
            // No translation unit can read this combination of arms, so the
            // range is not made of it (ADR-025 R2).
            dead.push_back(at);
            continue;
          }
          unproven = true;
          if (role == Role::None)
            continue;
        }
        if (agreed && *agreed != role) {
          fail(ComplexityFailureKind::VaryingRole);
          return failed();
        }
        agreed = role;
        // ADR-030: a token that ends a statement in some arm is one
        // statement, however the other arms read it. Unlike a role, it never
        // changes what another point is, so it does not need to agree.
        if (statement)
          readings.push_back({Read::Statement, tokenAt, 0});
        for (const auto &reading : readings) {
          if (only)
            direct.push_back(reading);
          else
            note(state, reading);
        }
      }
      if (unproven)
        return failed();
      for (size_t at = dead.size(); at-- > 0;) {
        held -= slots(active[dead[at]]);
        active.erase(active.begin() + dead[at]);
      }
      if (active.empty()) {
        failure = ComplexityFailureKind::UnprovenSyntax;
        return failed();
      }
      if (agreed)
        count(*agreed);
      for (size_t j = 0; j < active.size(); ++j) {
        for (size_t k = j + 1; k < active.size();) {
          if (active[j] == active[k]) {
            active[j].history = join(active[j].history, active[k].history);
            held -= slots(active[k]);
            active.erase(active.begin() + k);
          } else {
            ++k;
          }
        }
      }
      ++i;
    }
    // A state that is still open at the last `}` is a combination of arms
    // that does not close the function here.
    active.erase(std::remove_if(active.begin(), active.end(),
                                [](const State &state) {
                                  return !state.empty();
                                }),
                 active.end());
    if (!choices.empty() || active.empty())
      return failed();
    decide();
    // Dropping combinations must not drop arms: an arm that no remaining
    // combination entered was not read, and a value would not count it
    // (ADR-001, ADR-018).
    for (size_t arm = 0; arm < entered.size(); ++arm)
      if (armHasTokens[arm] && !entered[arm]) {
        failure = ComplexityFailureKind::UnprovenSyntax;
        return failed();
      }
    BranchComplexity result;
    result.value = 1 + counts.branches + counts.loops + counts.conditions;
    result.branches = counts.branches;
    result.loops = counts.loops;
    result.conditions = counts.conditions;
    result.returns = counts.returns;
    result.nesting = counts.nesting;
    result.statements = counts.statements;
    result.continuations = counts.continuations;
    if (varying)
      result.cognitiveVaries = tokens[*varying].range;
    else
      result.cognitive = counts.cognitive;
    return result;
  }

private:
  struct Counts {
    int64_t branches = 0;
    int64_t loops = 0;
    int64_t conditions = 0;
    int64_t returns = 0;
    int64_t nesting = 0;
    int64_t statements = 0;
    int64_t continuations = 0;
    int64_t cognitive = 0;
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
  static uint32_t depthOf(const State &state) {
    uint32_t depth = 1;
    for (const auto &f : state)
      if (f.kind == Kind::MaybeElse || f.kind == Kind::ElseBody ||
          f.kind == Kind::LoopBody || f.kind == Kind::SwitchBody ||
          f.kind == Kind::DoBody)
        ++depth;
    return depth;
  }

  // ADR-039: an `&&` or `||` is a point unless it continues a sequence of
  // the same operator in its complete expression, the nearest Run.
  void logical(State &state, Logical op) {
    auto run = std::find_if(state.rbegin(), state.rend(), [](const Frame &f) {
      return f.kind != Kind::Group;
    });
    readings.push_back({Read::Operator, tokenAt, run->last != op ? 1u : 0u});
    run->last = op;
  }

  void note(State &state, Reading reading) {
    nodes.push_back({state.history, 0, reading});
    state.history = static_cast<uint32_t>(nodes.size() - 1);
  }

  uint32_t join(uint32_t a, uint32_t b) {
    if (a == b || b == 0)
      return a;
    if (a == 0)
      return b;
    nodes.push_back({a, b, {}});
    return static_cast<uint32_t>(nodes.size() - 1);
  }

  // The values of every reading of the remaining combinations: each token
  // counts once (ADR-001), a structure at its deepest (ADR-039, as
  // NESTING_DEPTH), and an operator only when all of them give it the same
  // points.
  void decide() {
    std::vector<Reading> read = std::move(direct);
    std::vector<bool> seen(nodes.size(), false);
    std::vector<uint32_t> pending;
    for (const auto &state : active)
      pending.push_back(state.history);
    while (!pending.empty()) {
      const auto at = pending.back();
      pending.pop_back();
      if (at == 0 || seen[at])
        continue;
      seen[at] = true;
      const auto &node = nodes[at];
      if (node.reading.kind != Read::Nothing)
        read.push_back(node.reading);
      pending.push_back(node.first);
      pending.push_back(node.second);
    }
    std::sort(read.begin(), read.end(), [](const Reading &a, const Reading &b) {
      return std::tie(a.at, a.kind, a.value) < std::tie(b.at, b.kind, b.value);
    });
    entered.assign(armHasTokens.size(), false);
    for (size_t first = 0; first < read.size();) {
      size_t last = first;
      while (last + 1 < read.size() && read[last + 1].at == read[first].at &&
             read[last + 1].kind == read[first].kind)
        ++last;
      // Sorted by value: the group's smallest and largest.
      const auto &low = read[first];
      const auto &high = read[last];
      switch (low.kind) {
      case Read::Nothing:
        break;
      case Read::Arm:
        entered[low.at] = true;
        break;
      case Read::Statement:
        ++counts.statements;
        break;
      case Read::Continuation:
        ++counts.continuations;
        break;
      case Read::Structure:
        counts.nesting = std::max<int64_t>(counts.nesting, high.value);
        counts.cognitive += high.value;
        break;
      case Read::Else:
        ++counts.cognitive;
        break;
      case Read::Operator:
        if (low.value != high.value) {
          if (!varying)
            varying = low.at;
        } else {
          counts.cognitive += low.value;
        }
        break;
      }
      first = last + 1;
    }
  }

  BranchComplexity failed() const {
    return {std::nullopt, ComplexityFailure{failure, current}};
  }

  // The token cannot continue the state's structure in any translation unit:
  // `else` without an `if`, a closer that closes nothing. The state is a
  // combination of arms that cannot exist.
  bool deadEnd() {
    deadState = true;
    return false;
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

  // The parent expectation is overwritten when the child closes, so a
  // suspended parent never distinguishes states by dead information.
  bool pushChild(State &state, Frame child) {
    state.back().expect = Expect::Operator;
    return push(state, child);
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
      if (const auto same = std::find(dest.begin(), dest.end(), state);
          same != dest.end()) {
        same->history = join(same->history, state.history);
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

  // The states that read the arm that starts here have entered it.
  void enterArm(Choice &choice) {
    choice.arm = static_cast<uint32_t>(armHasTokens.size());
    armHasTokens.push_back(false);
    for (auto &state : active)
      note(state, {Read::Arm, choice.arm, 0});
  }

  bool directive(DirectiveKind kind) {
    switch (kind) {
    case DirectiveKind::If:
    case DirectiveKind::Ifdef:
    case DirectiveKind::Ifndef:
      if (!reserve(1))
        return false;
      choices.emplace_back();
      if (!copy(choices.back().entry, active))
        return false;
      enterArm(choices.back());
      return true;
    case DirectiveKind::Elif:
    case DirectiveKind::ElifDefined:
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
        if (!copy(active, choice.entry))
          return false;
        enterArm(choice);
        return true;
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
    case DirectiveKind::Define:
    case DirectiveKind::Other:
      return true;
    }
    return false;
  }

  bool step(State &state, const SourceToken &token, Role &role,
            bool &statement);
  static void classifyForInit(Frame &frame, const SourceToken &token);
  bool opaque(State &state, const SourceToken &token, Role &role);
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
  bool deadState = false;
  uint32_t tokenAt = 0;
  // What the state being stepped reads at the token.
  std::vector<Reading> readings;
  // Readings of the only state outside all conditionals.
  std::vector<Reading> direct;
  std::vector<Node> nodes = std::vector<Node>(1);
  std::vector<bool> armHasTokens;
  std::vector<bool> entered;
  // The first operator whose points vary between remaining combinations.
  std::optional<uint32_t> varying;
};

bool Scanner::step(State &state, const SourceToken &token, Role &role,
                   bool &statement) {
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
      continue;
    case Kind::Statement: {
      // The first token of an `else` body: an `if` here is an `else if`,
      // which gives the `else` nothing (ADR-039).
      bool startsElse = false;
      if (state.size() >= 2 && state[state.size() - 2].elseAt != 0) {
        auto &parent = state[state.size() - 2];
        startsElse = true;
        if (word != "if")
          readings.push_back({Read::Else, parent.elseAt, 0});
        parent.elseAt = 0;
      }
      if (kind == tok::r_brace && state.size() >= 2 &&
          state[state.size() - 2].kind == Kind::Block) {
        // A label at the end of a block (C23, GNU): no statement follows.
        pop(state);
        continue;
      }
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
        if (word == "if" && startsElse) {
          // `else if` continues the chain at the same depth: the else is
          // not a body enclosing the if. Restart on the same token.
          state[state.size() - 2] = state.back();
          state.pop_back();
          --held;
          continue;
        }
        readings.push_back({Read::Structure, tokenAt, depthOf(state)});
        statement = true;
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
                                                  ? End::ForHeader
                                                  : End::Condition});
      }
      if (word == "case" || word == "default") {
        if (!hasSwitch(state))
          return deadEnd(); // no `switch` to own the label
        if (word == "case") {
          role = Role::Case;
          frame = {Kind::Run, End::Case};
        } else {
          role = Role::Default;
          frame = {Kind::LabelColon};
        }
        return true;
      }
      if (word == "else")
        return deadEnd(); // no `if` to continue
      if (kind == tok::raw_identifier && !controlWord(word) &&
          word != "return" && word != "break" && word != "continue" &&
          word != "goto" && word != "sizeof" && word != "__extension__" &&
          !typeWord(word) && !qualifier(word)) {
        frame = {Kind::LabelOrRun};
        return true;
      }
      frame = {Kind::Run, End::Semi};
      continue;
    }
    case Kind::LabelOrRun:
      if (kind == tok::colon) {
        frame = {Kind::Statement};
        return true;
      }
      frame = {Kind::Run, End::Semi, Expect::Value};
      if (kind == tok::l_paren)
        frame.head = Head::Name;
      continue;
    case Kind::OpenHeader:
      if (kind != tok::l_paren)
        return deadEnd();
      frame.kind = Kind::Run;
      frame.expect = Expect::Start;
      if (frame.end == End::ForHeader)
        frame.forInit = ForInit::Start;
      return true;
    case Kind::MaybeElse:
    case Kind::MacroBlock:
      if (word == "else") {
        frame = {Kind::ElseBody};
        frame.elseAt = tokenAt;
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
        return deadEnd();
      role = Role::DoTail;
      frame = {Kind::DoSemi};
      return push(state, {Kind::OpenHeader, End::DoCondition});
    case Kind::DoSemi:
      if (kind != tok::semi)
        return deadEnd();
      pop(state);
      return true;
    case Kind::LabelColon:
      if (kind != tok::colon)
        return deadEnd();
      frame = {Kind::Statement};
      return true;
    case Kind::Run:
      switch (frame.end) {
      case End::Semi:
        if (kind == tok::semi) {
          // A declaration or expression statement ends at its `;`. One that
          // ends at `}` instead (a macro call) is not a statement.
          statement = true;
          pop(state);
          return true;
        }
        if (kind == tok::r_brace && state.size() >= 2 &&
            state[state.size() - 2].kind == Kind::Block) {
          // The last statement of a block may lack its `;` (a macro call).
          pop(state);
          continue;
        }
        if (kind == tok::l_brace && frame.head == Head::Closed) {
          // `NAME(args) { ... }`: the macro is opaque, the block is a
          // compound statement whose structure is counted.
          frame = {Kind::MacroBlock};
          if (!push(state, {Kind::Statement}))
            return false;
          continue;
        }
        break;
      case End::Case:
        if (kind == tok::colon) {
          if (frame.questions != 0) {
            --frame.questions;
            --held;
            frame.expect = Expect::Operator;
            return true;
          }
          pop(state);
          return push(state, {Kind::Statement});
        }
        break;
      case End::Condition:
      case End::ForHeader:
      case End::DoCondition:
        if (frame.end == End::ForHeader && frame.forInit != ForInit::Done) {
          // The first clause: a declaration is a statement at its `;`.
          if (kind == tok::semi) {
            statement = frame.forInit == ForInit::Declaration;
            frame.forInit = ForInit::Done;
            frame.expect = Expect::Start;
            frame.last = Logical::None; // the clause is a complete expression
            return true;
          }
          classifyForInit(frame, token);
        }
        if (kind == tok::r_paren) {
          const auto end = frame.end;
          pop(state);
          return end == End::DoCondition || push(state, {Kind::Statement});
        }
        if (kind == tok::semi && frame.end == End::ForHeader) {
          frame.expect = Expect::Start;
          frame.last = Logical::None;
          return true;
        }
        break;
      default:
        break;
      }
      return opaque(state, token, role);
    case Kind::Group:
      return opaque(state, token, role);
    }
  }
  return deadEnd(); // the function's block is already closed
}

// Classifies the first clause of a `for` header from its leading tokens and
// leaves the token to the opaque scan.
void Scanner::classifyForInit(Frame &frame, const SourceToken &token) {
  const bool name = token.kind == tok::raw_identifier;
  switch (frame.forInit) {
  case ForInit::Start:
    frame.forInit = !name                             ? ForInit::Done
                    : declarationWord(token.spelling) ? ForInit::Declaration
                    : controlWord(token.spelling)     ? ForInit::Done
                                                      : ForInit::Name;
    break;
  case ForInit::Name:
    frame.forInit = name                  ? ForInit::Declaration
                    : token.kind == tok::star ? ForInit::Pointer
                                              : ForInit::Done;
    break;
  case ForInit::Pointer:
    frame.forInit = name                      ? ForInit::Declaration
                    : token.kind == tok::star ? ForInit::Pointer
                                              : ForInit::Done;
    break;
  case ForInit::Declaration:
  case ForInit::Done:
    break;
  }
}

// One token of an opaque run or a delimiter group (ADR-018). Nothing is
// checked except what the counted points need: `?`, `&&`/`||`, `return`,
// delimiter balance and the absence of statements that this scan would have
// to prove (control keywords, GNU statement expressions).
bool Scanner::opaque(State &state, const SourceToken &token, Role &role) {
  auto &frame = state.back();
  const auto kind = token.kind;
  const auto word = token.spelling;
  const bool group = frame.kind == Kind::Group;
  const bool done = operandDone(frame.expect);

  if (!group && frame.head != Head::None)
    frame.head = frame.head == Head::Name && kind == tok::l_paren
                     ? Head::Open
                     : Head::None;

  if (group && kind == closerOf(frame.end)) {
    Expect result = Expect::Value;
    if (frame.end == End::Paren) {
      if (frame.expect == Expect::TypeName && frame.typeSeen)
        result = frame.flag ? Expect::Value : Expect::Operator;
      else if (frame.expect == Expect::SingleName && !frame.flag)
        result = Expect::MaybeCast;
    }
    pop(state);
    state.back().expect = result;
    if (state.back().head == Head::Open)
      state.back().head = Head::Closed;
    return true;
  }
  if (kind == tok::r_paren || kind == tok::r_square || kind == tok::r_brace)
    return deadEnd(); // a closer that closes nothing here

  if (kind == tok::raw_identifier) {
    if (word == "default" && group && frame.end == End::Paren) {
      frame.expect = Expect::Operator; // _Generic association
      return true;
    }
    if (controlWord(word) || word == "default")
      return false; // a control structure inside an opaque run
    // ADR-043: one reading per keyword, like each statement it starts.
    if (word == "return" || word == "break" || word == "continue" ||
        word == "goto")
      readings.push_back({Read::Continuation, tokenAt, 0});
    if (word == "return") {
      role = Role::Return;
      frame.expect = Expect::Operator;
      return true;
    }
    if (word == "sizeof" || word == "_Alignof") {
      frame.expect = Expect::SizeOperand;
      return true;
    }
    if (word == "__extension__") {
      // Unsupported GNU prefix: neither a left operand nor evidence against
      // one, so a following `&&` cannot be classified.
      frame.expect = Expect::MaybeCast;
      return true;
    }
    if (group && frame.end == End::Paren &&
        (frame.expect == Expect::Start || frame.expect == Expect::TypeName) &&
        (typeWord(word) || qualifier(word))) {
      frame.expect = Expect::TypeName;
      frame.typeSeen |= typeWord(word);
      return true;
    }
    frame.expect = group && frame.end == End::Paren &&
                           frame.expect == Expect::Start
                       ? Expect::SingleName
                       : Expect::Value;
    return true;
  }
  if (kind == tok::star && frame.expect == Expect::TypeName && frame.typeSeen)
    return true;

  switch (kind) {
  case tok::ampamp:
    if (frame.expect == Expect::MaybeCast)
      return false; // `(T) &&label` or `(x) && y`: no proof which
    role = done ? Role::And : Role::LabelAddress;
    if (role == Role::And)
      logical(state, Logical::And);
    frame.expect = Expect::Operator;
    return true;
  case tok::pipepipe:
    role = Role::Or;
    logical(state, Logical::Or);
    frame.expect = Expect::Operator;
    return true;
  case tok::question:
    role = Role::Ternary;
    if (!group && frame.end == End::Case) {
      if (!reserve(1))
        return false;
      ++frame.questions;
    }
    frame.expect = Expect::Operator;
    return true;
  case tok::l_paren: {
    Frame child{Kind::Group, End::Paren};
    child.flag = done || frame.expect == Expect::SizeOperand;
    return pushChild(state, child);
  }
  case tok::l_square:
    return pushChild(state, {Kind::Group, End::Square});
  case tok::l_brace:
    if (group && frame.end == End::Paren && frame.expect == Expect::Start)
      return false; // GNU statement expression: statements to prove
    return pushChild(state, {Kind::Group, End::Brace});
  case tok::semi:
    if (!group)
      return deadEnd(); // a `;` inside a header or a `case`
    frame.expect = Expect::Start;
    return true;
  case tok::plusplus:
  case tok::minusminus:
    frame.expect = done ? Expect::Value : Expect::Operator;
    return true;
  default:
    frame.expect = literal(kind) || stringLiteral(kind) ? Expect::Value
                                                         : Expect::Operator;
    return true;
  }
}

} // namespace

BranchComplexity scanBranchComplexity(Tokens body) {
  assert(body.size() >= 2 && body.front().kind == tok::l_brace &&
         body.back().kind == tok::r_brace);
  return Scanner(body).run();
}

} // namespace lcm
