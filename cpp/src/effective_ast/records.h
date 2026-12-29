#ifndef LCM_EFFECTIVE_AST_RECORDS_H
#define LCM_EFFECTIVE_AST_RECORDS_H

#include "clang/Basic/SourceLocation.h"

#include <cstdint>
#include <optional>
#include <string>
#include <tuple>
#include <vector>

namespace clang {
class ASTContext;
class Decl;
class RecordDecl;
} // namespace clang

namespace lcm {

// ADR-062: a member whose type reaches a definition through arrays and
// pointers (a function type ends it): where the member is named (the
// declarator's name; an anonymous member's nested record keyword), and the
// definition this unit's Clang sees.
struct ReachingMember {
  clang::SourceLocation member;
  const clang::RecordDecl *target;
};

// ADR-080: where Clang places one FieldDecl, in bits from the start of its
// record. `name` is absent for an anonymous member and an unnamed bit-field.
struct MemberLayout {
  std::optional<std::string> name;
  int64_t offsetBits;
  // A bit-field's declared width, else its type's size (0 for a flexible
  // array member).
  int64_t sizeBits;
  bool bitField;
  auto key() const { return std::tie(name, offsetBits, sizeBits, bitField); }
  bool operator<(const MemberLayout &other) const {
    return key() < other.key();
  }
  bool operator==(const MemberLayout &other) const {
    return key() == other.key();
  }
};

// ADR-080: a definition's layout as Clang computes it for the target, its
// FieldDecls in declaration order, unnamed bit-fields included.
struct RecordLayout {
  int64_t sizeBytes;
  int64_t alignmentBytes;
  std::vector<MemberLayout> members;
  auto key() const { return std::tie(sizeBytes, alignmentBytes, members); }
  bool operator<(const RecordLayout &other) const {
    return key() < other.key();
  }
  bool operator==(const RecordLayout &other) const {
    return key() == other.key();
  }
};

// ADR-059: one `struct`/`union` definition Clang read, with the E shape of
// its members. `keyword` is the spelling location of the `struct`/`union`
// keyword; in a macro's replacement list it is spelled in the `#define`.
struct RecordEvidence {
  clang::SourceLocation keyword;
  // The FieldDecls; an anonymous nested record counts one, an unnamed
  // bit-field none.
  int64_t members;
  // The most pointer levels of a member's canonical type, arrays looked
  // through, a function type ends it.
  int64_t pointers;
  // The most array levels from the outside of a member's canonical type, a
  // pointer ends it.
  int64_t dimensions;
  // 1 + the greatest depth of a by-value member's record (an array's element
  // included), 1 without one.
  int64_t nesting;
  // ADR-064: the FieldDecls that are bit-fields, unnamed ones included.
  int64_t bitFields;
  RecordLayout layout;
  // ADR-062: the members with a visible definition, in member order.
  std::vector<ReachingMember> targets;
};

// The definitions in `decl`, its nested declarations and the bodies of its
// functions, in traversal order.
void collectRecords(clang::ASTContext &ctx, clang::Decl &decl,
                    std::vector<RecordEvidence> &out);

} // namespace lcm

#endif
