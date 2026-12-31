#ifndef LCM_EFFECTIVE_AST_RECORDS_H
#define LCM_EFFECTIVE_AST_RECORDS_H

#include "clang/Basic/SourceLocation.h"

#include "llvm/ADT/STLFunctionalExtras.h"

#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <tuple>
#include <vector>

namespace clang {
class ASTContext;
class Decl;
class RecordDecl;
class TagDecl;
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

// ADR-062: a place in the unit's analyzed files: the file (0: the main file,
// i + 1: the i-th header) and the [line, column] there.
using FilePlace = std::array<uint32_t, 3>;

// ADR-107: where the keyword of a definition is written, if the definition is
// an entity of an analyzed file.
using EntityAt =
    llvm::function_ref<std::optional<FilePlace>(const clang::TagDecl &)>;

// ADR-107: what a member's type is, by its canonical type without qualifiers
// and `_Atomic`, an array by its elements.
enum class TypeKind {
  SignedInteger,
  UnsignedInteger,
  Boolean,
  Floating,
  Pointer,
  Enum,
  Struct,
  Union,
  Other,
};

struct MemberType {
  TypeKind kind;
  // An element's size; with `_Atomic`, that of the atomic type.
  int64_t elementBits;
  // The array lengths from the outside; none for an array without a length.
  std::vector<std::optional<int64_t>> dimensions;
  // Clang's spelling of the element's canonical type, `_Atomic` included.
  std::string spelling;
  // The definition of an enum, a struct or a union, as EntityAt has it.
  std::optional<FilePlace> target;
  auto key() const {
    return std::tie(kind, elementBits, dimensions, spelling, target);
  }
  bool operator<(const MemberType &other) const { return key() < other.key(); }
  bool operator==(const MemberType &other) const {
    return key() == other.key();
  }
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
  MemberType type;
  auto key() const {
    return std::tie(name, offsetBits, sizeBits, bitField, type);
  }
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
  bool bigEndian; // ADR-107: of the target.
  std::vector<MemberLayout> members;
  // ADR-112: the names of the declarators that only name the definition (not
  // a pointer, an array or a function) in the `typedef` declaration whose
  // specifiers define it, in reading order, once each, as this unit's Clang
  // read them after macro expansion.
  std::vector<std::string> typedefNames;
  auto key() const {
    return std::tie(sizeBytes, alignmentBytes, bigEndian, members,
                    typedefNames);
  }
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

struct EnumConstant {
  std::string name;
  std::string value; // Decimal.
  auto key() const { return std::tie(name, value); }
  bool operator<(const EnumConstant &other) const {
    return key() < other.key();
  }
};

// ADR-107: one `enum` definition Clang read that is an entity of an analyzed
// file.
struct EnumEvidence {
  FilePlace at;
  // The tag, else the first typedef name of the definition's declaration.
  std::optional<std::string> name;
  // Of the integer type Clang chose.
  int64_t sizeBits;
  bool isSigned;
  std::vector<EnumConstant> constants; // In declaration order.
  auto key() const {
    return std::tie(at, name, sizeBits, isSigned, constants);
  }
  bool operator<(const EnumEvidence &other) const { return key() < other.key(); }
};

// The definitions in `decl`, its nested declarations and the bodies of its
// functions, in traversal order.
void collectTypes(clang::ASTContext &ctx, clang::Decl &decl, EntityAt entityAt,
                  std::vector<RecordEvidence> &records,
                  std::vector<EnumEvidence> &enums);

} // namespace lcm

#endif
