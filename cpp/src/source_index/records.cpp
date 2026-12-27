#include "source_index/records.h"

#include "clang/Basic/IdentifierTable.h"
#include "clang/Basic/TokenKinds.h"

#include <algorithm>
#include <cstdint>
#include <optional>
#include <string>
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
        items.push_back({ItemKind::Arm, i});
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
