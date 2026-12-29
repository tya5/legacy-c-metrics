#include "source_index/records.h"

#include "clang/Basic/IdentifierTable.h"
#include "clang/Basic/TokenKinds.h"

#include <algorithm>
#include <cstdint>
#include <optional>
#include <set>
#include <string>
#include <tuple>
#include <utility>
#include <vector>

namespace lcm {
namespace {

namespace tok = clang::tok;

// The scan sees the file as tokens and conditional directives; every other
// directive is skipped whole (its replacement list is not code).
enum class ItemKind { Token, Start, Arm, End };
struct Item {
  ItemKind kind;
  std::size_t token;
  // An `Arm` that is read when no other arm of its group is.
  bool isElse = false;
};

class RecordScanner {
public:
  RecordScanner(llvm::ArrayRef<SourceToken> tokens,
                const clang::LangOptions &language)
      : tokens(tokens), identifiers(language) {
    for (std::size_t i = 0; i < tokens.size();) {
      const auto pp = directiveAt(tokens.drop_front(i));
      if (!pp) {
        items.push_back({ItemKind::Token, i});
        ++i;
        continue;
      }
      switch (pp->kind) {
      case DirectiveKind::If:
      case DirectiveKind::Ifdef:
      case DirectiveKind::Ifndef:
        items.push_back({ItemKind::Start, i});
        break;
      case DirectiveKind::Elif:
      case DirectiveKind::ElifDefined:
      case DirectiveKind::Else:
        items.push_back(
            {ItemKind::Arm, i, pp->kind == DirectiveKind::Else});
        break;
      case DirectiveKind::Endif:
        items.push_back({ItemKind::End, i});
        break;
      default:
        break;
      }
      i += pp->tokens.size();
    }
  }

  void run(SourceIndex &result) {
    std::vector<Position> bodies;
    for (const auto &function : result.functions)
      bodies.push_back(function.braces.open);
    for (std::size_t k = 0; k < items.size(); ++k) {
      if (items[k].kind != ItemKind::Token || !isAggregateKeyword(k))
        continue;
      const auto head = definitionHead(k);
      if (!head)
        continue;
      // `struct tag make(void) {` is a function returning a struct: its `{`
      // is a body the function scan found.
      if (std::find(bodies.begin(), bodies.end(),
                    tokens[items[head->open].token].range.start) !=
          bodies.end())
        continue;
      const auto close = matchingBrace(head->open);
      if (!close) {
        result.recordsUndetermined = true;
        continue;
      }
      SourceRecord record;
      record.isUnion = word(k) == "union";
      if (head->bare == 1)
        record.name = tokens[items[head->tag].token].spelling.str();
      record.position = tokens[items[k].token].range.start;
      record.range = {record.position, tokens[items[*close].token].range.end};
      if (const auto shape = membersOf(head->open + 1, *close)) {
        record.shape = {shape->members, shape->pointers, shape->dimensions};
      }
      record.aliases = aliasesOf(k, *close);
      result.records.push_back(std::move(record));
    }
  }

private:
  const SourceToken &at(std::size_t item) const {
    return tokens[items[item].token];
  }
  bool isToken(std::size_t item) const {
    return items[item].kind == ItemKind::Token;
  }
  llvm::StringRef word(std::size_t item) const { return at(item).spelling; }

  bool isAggregateKeyword(std::size_t item) const {
    return at(item).kind == tok::raw_identifier &&
           (word(item) == "struct" || word(item) == "union");
  }

  bool isKeyword(const SourceToken &token) const {
    return token.kind == tok::raw_identifier &&
           identifiers.get(token.spelling).getTokenID() != tok::identifier;
  }

  static bool isAttributeWord(llvm::StringRef spelling) {
    return spelling == "__attribute__" || spelling == "__attribute" ||
           spelling == "__declspec" || spelling == "_Alignas" ||
           spelling == "alignas";
  }

  // The item after `item` that is a token, or the item count.
  std::size_t nextToken(std::size_t item) const {
    do {
      ++item;
    } while (item < items.size() && !isToken(item));
    return item;
  }

  // The item of the `)` that closes the `(` at `open` among the tokens, or
  // the item count.
  std::size_t closingParen(std::size_t open) const {
    int depth = 0;
    for (std::size_t i = open; i < items.size(); ++i) {
      if (!isToken(i))
        continue;
      depth += at(i).kind == tok::l_paren;
      depth -= at(i).kind == tok::r_paren;
      if (depth == 0)
        return i;
    }
    return items.size();
  }

  // What stands between a `struct`/`union` keyword and a body's `{`.
  struct Head {
    std::size_t open;
    // The identifiers without a parenthesised group after them; one of them
    // is the tag when there is exactly one, `tag` its item.
    int bare = 0;
    std::size_t tag = 0;
  };

  // ADR-054: the keyword is followed only by identifiers and, after an
  // identifier, parenthesised groups (`__attribute__((...))`, `ALIGN(4)`),
  // then `{`. Anything else is a use or a declaration, not a definition.
  std::optional<Head> definitionHead(std::size_t keyword) const {
    Head head{};
    for (std::size_t i = nextToken(keyword); i < items.size();) {
      if (at(i).kind == tok::l_brace) {
        head.open = i;
        return head;
      }
      if (at(i).kind != tok::raw_identifier)
        return std::nullopt;
      const auto next = nextToken(i);
      if (next < items.size() && at(next).kind == tok::l_paren) {
        i = nextToken(closingParen(next));
        continue;
      }
      if (isKeyword(at(i)))
        return std::nullopt;
      ++head.bare;
      head.tag = i;
      i = next;
    }
    return std::nullopt;
  }

  // The `}` that closes the `{` at `open`. Every conditional group inside the
  // body must leave the braces as it found them in each of its arms, so that
  // the pair does not depend on the arm; otherwise there is none.
  std::optional<std::size_t> matchingBrace(std::size_t open) const {
    int depth = 1;
    std::vector<int> armBase;
    for (std::size_t i = open + 1; i < items.size(); ++i) {
      switch (items[i].kind) {
      case ItemKind::Token:
        if (at(i).kind == tok::l_brace) {
          ++depth;
        } else if (at(i).kind == tok::r_brace) {
          --depth;
          if (!armBase.empty() && depth < armBase.back())
            return std::nullopt;
          if (depth == 0)
            return i;
        }
        break;
      case ItemKind::Start:
        armBase.push_back(depth);
        break;
      case ItemKind::Arm:
        if (armBase.empty() || depth != armBase.back())
          return std::nullopt;
        break;
      case ItemKind::End:
        if (armBase.empty() || depth != armBase.back())
          return std::nullopt;
        armBase.pop_back();
        break;
      }
    }
    return std::nullopt;
  }

  // The shape of the members of the body between the braces at `open` and
  // `close` (items), or nothing when its declarators cannot be told: a
  // declaration that a conditional arm ends or continues differently, or
  // that is not closed by a `;`.
  std::optional<RecordShape> membersOf(std::size_t begin, std::size_t end) {
    RecordShape total;
    std::vector<std::size_t> member;
    // Per open group at the body's top level: it started inside a member.
    std::vector<bool> startedInMember;
    int depth = 0;
    for (std::size_t i = begin; i < end; ++i) {
      if (isToken(i)) {
        const auto kind = at(i).kind;
        if (depth == 0 && kind == tok::semi) {
          if (std::find(startedInMember.begin(), startedInMember.end(),
                        true) != startedInMember.end())
            return std::nullopt;
          if (!member.empty()) {
            const auto shape = analyzeMember(member);
            if (!shape)
              return std::nullopt;
            total.members += shape->members;
            total.pointers = std::max(total.pointers, shape->pointers);
            total.dimensions = std::max(total.dimensions, shape->dimensions);
            member.clear();
          }
          continue;
        }
        depth += kind == tok::l_brace;
        depth -= kind == tok::r_brace;
        member.push_back(i);
        continue;
      }
      if (depth > 0)
        continue;
      if (items[i].kind == ItemKind::Start) {
        startedInMember.push_back(!member.empty());
      } else if (items[i].kind == ItemKind::Arm ||
                 items[i].kind == ItemKind::End) {
        if (startedInMember.empty() ||
            startedInMember.back() != !member.empty())
          return std::nullopt;
        if (items[i].kind == ItemKind::End)
          startedInMember.pop_back();
      }
    }
    if (!member.empty())
      return std::nullopt;
    return total;
  }

  // Whether a declaration has a `typedef`; `Unknown` when that depends on the
  // arm, or when the definition is inside a parenthesis or a bracket of it.
  enum class Typedef { No, Yes, Unknown };

  static bool endsDeclaration(tok::TokenKind kind) {
    return kind == tok::semi || kind == tok::l_brace || kind == tok::r_brace;
  }
  bool isTypedef(std::size_t item) const {
    return at(item).kind == tok::raw_identifier && word(item) == "typedef";
  }

  // The `Start` of the conditional group the arm or the end at `item` is of,
  // or the first item.
  std::size_t groupStart(std::size_t item) const {
    int open = 1;
    while (item > 0) {
      --item;
      open += items[item].kind == ItemKind::End;
      open -= items[item].kind == ItemKind::Start;
      if (open == 0)
        break;
    }
    return item;
  }

  // The `End` of the conditional group the arm at `item` is of, or the item
  // count.
  std::size_t groupEnd(std::size_t item) const {
    int open = 1;
    while (++item < items.size()) {
      open += items[item].kind == ItemKind::Start;
      open -= items[item].kind == ItemKind::End;
      if (open == 0)
        break;
    }
    return item;
  }

  // What a conditional group before a declaration's rest leaves to it.
  struct ClosedGroup {
    // An arm ends within a declaration that has a `typedef`.
    bool leavesTypedef = false;
    // An earlier declaration ends in some arm; in every one of them, one of
    // which is always read.
    bool someArmEnds = false;
    bool everyArmEnds = true;
  };
  ClosedGroup closedGroup(std::size_t start, std::size_t end) const {
    ClosedGroup group;
    bool pendingTypedef = false;
    bool armEnds = false;
    bool hasElse = false;
    int open = 0;
    for (std::size_t i = start + 1; i <= end; ++i) {
      if (isToken(i)) {
        if (endsDeclaration(at(i).kind)) {
          pendingTypedef = false;
          group.someArmEnds = true;
          armEnds |= open == 0;
        } else {
          pendingTypedef |= isTypedef(i);
        }
        continue;
      }
      if (items[i].kind == ItemKind::Start) {
        ++open;
        continue;
      }
      if (open == 0) {
        group.leavesTypedef |= pendingTypedef;
        group.everyArmEnds &= armEnds;
        armEnds = false;
        pendingTypedef = false;
        hasElse |= items[i].isElse;
      }
      open -= items[i].kind == ItemKind::End;
    }
    group.everyArmEnds &= hasElse;
    return group;
  }

  // The `typedef` among the specifiers before the keyword at `keyword`.
  Typedef typedefBefore(std::size_t keyword) const {
    int groups = 0;
    bool enclosed = false;
    bool endsInAnArm = false;
    for (std::size_t i = keyword; i > 0;) {
      --i;
      switch (items[i].kind) {
      case ItemKind::Token: {
        const auto kind = at(i).kind;
        if (endsDeclaration(kind))
          return Typedef::No;
        if (kind == tok::r_paren || kind == tok::r_square) {
          ++groups;
        } else if (kind == tok::l_paren || kind == tok::l_square) {
          if (groups == 0)
            enclosed = true;
          else
            --groups;
        } else if (groups == 0 && isTypedef(i)) {
          return enclosed || endsInAnArm ? Typedef::Unknown : Typedef::Yes;
        }
        break;
      }
      case ItemKind::Start:
        break;
      case ItemKind::Arm:
        // The keyword is in a later arm: the earlier ones are not read with it.
        i = groupStart(i);
        break;
      case ItemKind::End: {
        const auto start = groupStart(i);
        const auto group = closedGroup(start, i);
        if (group.leavesTypedef)
          return Typedef::Unknown;
        if (group.everyArmEnds)
          return Typedef::No;
        endsInAnArm |= group.someArmEnds;
        i = start;
        break;
      }
      }
    }
    return Typedef::No;
  }

  // The item that closes the group opened at `open`, unless a conditional arm
  // begins or ends within the group and not within it whole.
  std::optional<std::size_t> closingItem(std::size_t open,
                                         tok::TokenKind opening,
                                         tok::TokenKind closing) const {
    int depth = 0;
    int conditionals = 0;
    for (std::size_t i = open; i < items.size(); ++i) {
      if (isToken(i)) {
        depth += at(i).kind == opening;
        depth -= at(i).kind == closing;
        if (depth == 0)
          return conditionals == 0 ? std::optional(i) : std::nullopt;
      } else if (items[i].kind == ItemKind::Start) {
        ++conditionals;
      } else if (conditionals == 0) {
        return std::nullopt;
      } else {
        conditionals -= items[i].kind == ItemKind::End;
      }
    }
    return std::nullopt;
  }

  // One way to read a declarator (one choice of the arms within it).
  struct Declarator {
    // The bare identifiers, up to two; `name` is the item of the first.
    int bare = 0;
    std::size_t name = 0;
    // It is a pointer, an array or a function: its name is not the record's.
    bool derived = false;
    bool operator<(const Declarator &other) const {
      return std::tie(bare, name, derived) <
             std::tie(other.bare, other.name, other.derived);
    }
  };
  using Readings = std::set<Declarator>;

  // What follows a definition's `}` up to the `;`.
  struct Declarators {
    Typedef typedefWord = Typedef::No;
    // The items of the names of the declarators that are only a name; nothing
    // when the declaration's end, its separators or a name cannot be told.
    std::optional<std::set<std::size_t>> names;
  };
  Declarators declaratorsAfter(std::size_t close) const {
    struct Group {
      Readings before;
      Readings arms;
      bool hasElse = false;
    };
    Declarators result;
    std::set<std::size_t> names;
    // The conditional groups that open after the `}`.
    std::vector<Group> groups;
    Readings readings{Declarator{}};
    const auto derive = [&] {
      Readings derived;
      for (auto reading : readings) {
        reading.derived = true;
        derived.insert(reading);
      }
      readings = std::move(derived);
    };
    for (std::size_t i = close + 1; i < items.size(); ++i) {
      switch (items[i].kind) {
      case ItemKind::Token: {
        const auto kind = at(i).kind;
        if (kind == tok::semi || kind == tok::comma) {
          if (!groups.empty())
            return result;
          for (const auto &reading : readings) {
            if (reading.derived || reading.bare == 0)
              continue;
            if (reading.bare > 1)
              return result;
            names.insert(reading.name);
          }
          readings = {Declarator{}};
          if (kind == tok::semi) {
            result.names = std::move(names);
            return result;
          }
        } else if (kind == tok::star) {
          derive();
        } else if (kind == tok::l_paren || kind == tok::l_square) {
          const auto end =
              kind == tok::l_paren
                  ? closingItem(i, tok::l_paren, tok::r_paren)
                  : closingItem(i, tok::l_square, tok::r_square);
          if (!end)
            return result;
          // `[[` opens an attribute: no array bound begins with `[`.
          const bool attribute = kind == tok::l_square && isToken(i + 1) &&
                                 at(i + 1).kind == tok::l_square;
          if (!attribute)
            derive();
          i = *end;
        } else if (kind != tok::raw_identifier) {
          return result;
        } else if (i + 1 < items.size() && isToken(i + 1) &&
                   at(i + 1).kind == tok::l_paren) {
          const auto end = closingItem(i + 1, tok::l_paren, tok::r_paren);
          if (!end)
            return result;
          i = *end;
        } else if (isTypedef(i)) {
          result.typedefWord =
              groups.empty() ? Typedef::Yes : Typedef::Unknown;
        } else if (!isKeyword(at(i))) {
          Readings named;
          for (auto reading : readings) {
            if (reading.bare == 0)
              reading.name = i;
            reading.bare = std::min(reading.bare + 1, 2);
            named.insert(reading);
          }
          readings = std::move(named);
        }
        break;
      }
      case ItemKind::Start:
        groups.push_back({readings, {}});
        break;
      case ItemKind::Arm:
        if (groups.empty()) {
          // The definition is in an earlier arm: the later ones are not read
          // with it.
          i = groupEnd(i);
          break;
        }
        groups.back().arms.insert(readings.begin(), readings.end());
        groups.back().hasElse |= items[i].isElse;
        readings = groups.back().before;
        break;
      case ItemKind::End:
        if (groups.empty())
          break;
        readings.insert(groups.back().arms.begin(), groups.back().arms.end());
        if (!groups.back().hasElse)
          readings.insert(groups.back().before.begin(),
                          groups.back().before.end());
        groups.pop_back();
        break;
      }
    }
    return result;
  }

  // ADR-082: the names that the declaration of the definition from the keyword
  // at `keyword` to the `}` at `close` gives it as a `typedef`, in reading
  // order, each once; nothing when they cannot be told before expansion.
  std::optional<std::vector<std::string>> aliasesOf(std::size_t keyword,
                                                    std::size_t close) const {
    std::vector<std::string> aliases;
    const auto declarators = declaratorsAfter(close);
    auto given = typedefBefore(keyword);
    if (given == Typedef::No)
      given = declarators.typedefWord;
    if (given == Typedef::No)
      return aliases;
    if (!declarators.names)
      return std::nullopt;
    for (const auto item : *declarators.names) {
      auto name = at(item).spelling.str();
      if (std::find(aliases.begin(), aliases.end(), name) == aliases.end())
        aliases.push_back(std::move(name));
    }
    if (given == Typedef::Unknown && !aliases.empty())
      return std::nullopt;
    return aliases;
  }

  bool isTypeKeyword(tok::TokenKind kind) const {
    switch (kind) {
    case tok::kw_void:
    case tok::kw_char:
    case tok::kw_short:
    case tok::kw_int:
    case tok::kw_long:
    case tok::kw_float:
    case tok::kw_double:
    case tok::kw_signed:
    case tok::kw_unsigned:
    case tok::kw__Bool:
    case tok::kw__Complex:
    case tok::kw_struct:
    case tok::kw_union:
    case tok::kw_enum:
    case tok::kw_typeof:
    case tok::kw__Atomic:
    case tok::kw___int128:
      return true;
    default:
      return false;
    }
  }

  // One declarator's tokens: what makes it a member, and its `*` and `[ ]`.
  struct Segment {
    int identifiers = 0;
    bool typeKeyword = false;
    int64_t pointers = 0;
    int64_t dimensions = 0;
  };

  // ADR-054: the declarators of one member declaration (its tokens, nested
  // bodies included, without the `;`). `*` and `[` count outside parameter
  // lists, attribute groups and nested bodies; an unnamed bit-field is no
  // member; an anonymous nested struct/union without a declarator is one.
  std::optional<RecordShape> analyzeMember(const std::vector<std::size_t> &member) {
    std::vector<Segment> segments(1);
    int brace = 0;
    int paren = 0;
    int bracket = 0;
    bool afterColon = false;
    // A `struct`/`union`/`enum` used by its tag: the next identifier is the
    // tag, not a declarator's name.
    bool expectTag = false;
    // The bare identifiers in the head of the nested definition read last.
    std::optional<int> nestedBare;
    const SourceToken *previous = nullptr;
    const auto groupEnd = [&](std::size_t from) -> std::optional<std::size_t> {
      int open = 0;
      for (std::size_t p = from; p < member.size(); ++p) {
        open += at(member[p]).kind == tok::l_paren;
        open -= at(member[p]).kind == tok::r_paren;
        if (open == 0)
          return p;
      }
      return std::nullopt;
    };
    for (std::size_t p = 0; p < member.size(); ++p) {
      const auto &token = at(member[p]);
      Segment &segment = segments.back();
      if (brace > 0) {
        brace += token.kind == tok::l_brace;
        brace -= token.kind == tok::r_brace;
        previous = &token;
        continue;
      }
      if (token.kind == tok::l_brace) {
        brace = 1;
        expectTag = false;
      } else if (token.kind == tok::r_brace) {
        return std::nullopt;
      } else if (bracket > 0) {
        bracket += token.kind == tok::l_square;
        bracket -= token.kind == tok::r_square;
      } else if (token.kind == tok::l_square) {
        if (!afterColon)
          ++segment.dimensions;
        bracket = 1;
      } else if ((token.kind == tok::r_paren && paren == 0)) {
        return std::nullopt;
      } else if (token.kind == tok::l_paren) {
        if (previous && previous->kind == tok::r_paren) {
          // A parameter list.
          const auto end = groupEnd(p);
          if (!end)
            return std::nullopt;
          p = *end;
          previous = &at(member[p]);
          continue;
        }
        ++paren;
      } else if (token.kind == tok::r_paren) {
        --paren;
      } else if (token.kind == tok::comma && paren == 0) {
        segments.emplace_back();
        afterColon = false;
      } else if (token.kind == tok::colon && paren == 0) {
        afterColon = true;
      } else if (afterColon) {
        // The width of a bit-field.
      } else if (token.kind == tok::star) {
        ++segment.pointers;
      } else if (token.kind == tok::raw_identifier) {
        const auto spelling = token.spelling;
        const auto kind = identifiers.get(spelling).getTokenID();
        const bool reserved = kind != tok::identifier;
        const bool call = p + 1 < member.size() &&
                          at(member[p + 1]).kind == tok::l_paren;
        if (call && (isAttributeWord(spelling) || kind == tok::kw__Static_assert ||
                     kind == tok::kw__Alignas)) {
          // The group is not a declarator.
          const auto end = groupEnd(p + 1);
          if (!end)
            return std::nullopt;
          p = *end;
          previous = &at(member[p]);
          continue;
        }
        if (isTypeKeyword(kind))
          segment.typeKeyword = true;
        if (kind == tok::kw_struct || kind == tok::kw_union) {
          if (const auto head = definitionHead(member[p])) {
            // A nested definition: its head is not a declarator.
            nestedBare = head->bare;
            while (member[p + 1] != head->open)
              ++p;
            previous = &at(member[p]);
            continue;
          }
          expectTag = true;
        } else if (kind == tok::kw_enum) {
          expectTag = true;
        } else if (!reserved && expectTag) {
          expectTag = false;
        } else if (!reserved) {
          ++segment.identifiers;
        }
      }
      previous = &token;
    }
    if (brace != 0 || paren != 0 || bracket != 0)
      return std::nullopt;
    RecordShape shape;
    bool named = false;
    for (std::size_t s = 0; s < segments.size(); ++s) {
      const auto &segment = segments[s];
      if (segment.identifiers < (s == 0 && !segment.typeKeyword ? 2 : 1))
        continue;
      named = true;
      ++shape.members;
      shape.pointers = std::max(shape.pointers, segment.pointers);
      shape.dimensions = std::max(shape.dimensions, segment.dimensions);
    }
    if (!named && nestedBare) {
      // A nested definition without a declarator: anonymous (no bare
      // identifier) is a member, one with a tag is not (C11 6.7.2.1), and
      // with two or more it is not known which.
      if (*nestedBare >= 2)
        return std::nullopt;
      shape.members = *nestedBare == 0 ? 1 : 0;
    }
    return shape;
  }

  llvm::ArrayRef<SourceToken> tokens;
  mutable clang::IdentifierTable identifiers;
  std::vector<Item> items;
};

} // namespace

void findRecords(llvm::ArrayRef<SourceToken> tokens,
                 const clang::LangOptions &language, SourceIndex &result) {
  RecordScanner(tokens, language).run(result);
}

} // namespace lcm
