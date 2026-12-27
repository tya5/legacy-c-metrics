#ifndef LCM_EFFECTIVE_AST_RECORDS_H
#define LCM_EFFECTIVE_AST_RECORDS_H

#include "clang/Basic/SourceLocation.h"

#include <cstdint>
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
  // ADR-062: the members with a visible definition, in member order.
  std::vector<ReachingMember> targets;
};

// The definitions in `decl`, its nested declarations and the bodies of its
// functions, in traversal order.
void collectRecords(clang::ASTContext &ctx, clang::Decl &decl,
                    std::vector<RecordEvidence> &out);

} // namespace lcm

#endif
