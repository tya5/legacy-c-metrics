#include "effective_ast/records.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/AST/RecordLayout.h"
#include "clang/AST/RecursiveASTVisitor.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Basic/TargetInfo.h"

#include "llvm/ADT/DenseMap.h"
#include "llvm/ADT/StringExtras.h"

#include <algorithm>

namespace lcm {
namespace {

using namespace clang;

// A member type with its typedefs followed: the canonical type.
int64_t pointerLevels(QualType type) {
  int64_t levels = 0;
  type = type.getCanonicalType();
  for (;;) {
    if (const auto *pointer = dyn_cast<PointerType>(type.getTypePtr())) {
      ++levels;
      type = pointer->getPointeeType().getCanonicalType();
    } else if (const auto *array = dyn_cast<ArrayType>(type.getTypePtr())) {
      type = array->getElementType().getCanonicalType();
    } else {
      return levels;
    }
  }
}

int64_t arrayLevels(QualType type) {
  int64_t levels = 0;
  type = type.getCanonicalType();
  while (const auto *array = dyn_cast<ArrayType>(type.getTypePtr())) {
    ++levels;
    type = array->getElementType().getCanonicalType();
  }
  return levels;
}

// The record a member holds by value (through arrays), as Clang defines it,
// wherever it is defined; null for any other type.
const RecordDecl *byValueRecord(QualType type) {
  type = type.getCanonicalType();
  while (const auto *array = dyn_cast<ArrayType>(type.getTypePtr()))
    type = array->getElementType().getCanonicalType();
  if (const auto *record = type->getAs<RecordType>())
    return record->getDecl()->getDefinition();
  return nullptr;
}

// ADR-062: the definition a member type reaches through arrays and pointers,
// as this unit's Clang has it; null for a function type, a type without a
// visible definition or any other type.
const RecordDecl *reachedRecord(QualType type) {
  type = type.getCanonicalType();
  for (;;) {
    if (const auto *pointer = dyn_cast<PointerType>(type.getTypePtr()))
      type = pointer->getPointeeType().getCanonicalType();
    else if (const auto *array = dyn_cast<ArrayType>(type.getTypePtr()))
      type = array->getElementType().getCanonicalType();
    else
      break;
  }
  if (const auto *record = dyn_cast<RecordType>(type.getTypePtr()))
    return record->getDecl()->getDefinition();
  return nullptr;
}

TypeKind kindOf(const Type &type) {
  if (type.isEnumeralType())
    return TypeKind::Enum;
  if (const auto *record = dyn_cast<RecordType>(&type))
    return record->getDecl()->isUnion() ? TypeKind::Union : TypeKind::Struct;
  if (type.isPointerType())
    return TypeKind::Pointer;
  if (const auto *builtin = dyn_cast<BuiltinType>(&type)) {
    if (builtin->getKind() == BuiltinType::Bool)
      return TypeKind::Boolean;
    if (builtin->isSignedInteger())
      return TypeKind::SignedInteger;
    if (builtin->isUnsignedInteger())
      return TypeKind::UnsignedInteger;
    if (builtin->isFloatingPoint())
      return TypeKind::Floating;
  }
  return TypeKind::Other;
}

// ADR-107: the type of a member of a complete definition.
MemberType memberType(const ASTContext &ctx, QualType type, EntityAt entityAt) {
  MemberType result{TypeKind::Other, 0, {}, {}, std::nullopt};
  type = type.getCanonicalType();
  while (const auto *array = dyn_cast<ArrayType>(type.getTypePtr())) {
    if (const auto *constant = dyn_cast<ConstantArrayType>(array))
      result.dimensions.push_back(
          static_cast<int64_t>(constant->getSize().getZExtValue()));
    else
      result.dimensions.push_back(std::nullopt);
    type = array->getElementType().getCanonicalType();
  }
  type = type.getUnqualifiedType();
  result.elementBits = static_cast<int64_t>(ctx.getTypeSize(type));
  // A spelling with the place of an unnamed definition would differ between
  // checkouts and between versions of the file.
  auto policy = ctx.getPrintingPolicy();
  policy.AnonymousTagLocations = false;
  // C has no scopes of a struct; Clang would write `outer::(unnamed)`.
  policy.SuppressScope = true;
  result.spelling = type.getAsString(policy);
  if (const auto *atomic = dyn_cast<AtomicType>(type.getTypePtr()))
    type = atomic->getValueType().getCanonicalType();
  result.kind = kindOf(*type.getTypePtr());
  if (const auto *tag = type->getAsTagDecl())
    if (const auto *definition = tag->getDefinition())
      result.target = entityAt(*definition);
  return result;
}

// ADR-112: the definition a `typedef` declaration's specifiers define, seen
// through the declarators that make the type a pointer, an array or a
// function (`*p_t`, `a_t[2]`), parentheses and attributes; null when the
// specifiers only refer to a type declared elsewhere.
const TagDecl *definedBySpecifiers(QualType type, bool nameOnly) {
  for (;;) {
    const Type *ptr = type.getTypePtr();
    if (const auto *paren = dyn_cast<ParenType>(ptr))
      type = paren->getInnerType();
    else if (const auto *attributed = dyn_cast<AttributedType>(ptr))
      type = attributed->getModifiedType();
    else if (const auto *macro = dyn_cast<MacroQualifiedType>(ptr))
      type = macro->getUnderlyingType();
    else if (const auto *elaborated = dyn_cast<ElaboratedType>(ptr))
      return elaborated->getOwnedTagDecl();
    else if (nameOnly)
      return nullptr;
    else if (const auto *pointer = dyn_cast<PointerType>(ptr))
      type = pointer->getPointeeType();
    else if (const auto *array = dyn_cast<ArrayType>(ptr))
      type = array->getElementType();
    else if (const auto *function = dyn_cast<FunctionType>(ptr))
      type = function->getReturnType();
    else
      return nullptr;
  }
}

// ADR-112: the declarators of the `typedef` declaration that defines `record`
// follow it in its context, one declaration each; the names of those that
// only name it, in order, once each.
std::vector<std::string> typedefNamesOf(const RecordDecl *record) {
  std::vector<std::string> names;
  const auto defines = [&](const TypedefDecl &alias, bool nameOnly) {
    const auto *tag = definedBySpecifiers(alias.getUnderlyingType(), nameOnly);
    return tag && tag->getCanonicalDecl() == record->getCanonicalDecl();
  };
  for (const Decl *next = record->getNextDeclInContext(); next;
       next = next->getNextDeclInContext()) {
    const auto *alias = dyn_cast<TypedefDecl>(next);
    if (!alias || !defines(*alias, false))
      break;
    if (!defines(*alias, true))
      continue;
    const auto name = alias->getName().str();
    if (std::find(names.begin(), names.end(), name) == names.end())
      names.push_back(name);
  }
  return names;
}

// ADR-080. The unit had no error, so the definition is complete and valid.
RecordLayout layoutOf(const ASTContext &ctx, const RecordDecl *record,
                      EntityAt entityAt) {
  const auto &layout = ctx.getASTRecordLayout(record);
  RecordLayout result{layout.getSize().getQuantity(),
                      layout.getAlignment().getQuantity(),
                      ctx.getTargetInfo().isBigEndian(),
                      {},
                      typedefNamesOf(record)};
  for (const auto *field : record->fields()) {
    std::optional<std::string> name;
    if (field->getIdentifier())
      name = field->getName().str();
    const auto size = field->isBitField()
                          ? uint64_t{field->getBitWidthValue(ctx)}
                          : ctx.getTypeSize(field->getType());
    result.members.push_back(
        {std::move(name),
         static_cast<int64_t>(layout.getFieldOffset(field->getFieldIndex())),
         static_cast<int64_t>(size), field->isBitField(),
         memberType(ctx, field->getType(), entityAt)});
  }
  return result;
}

class Shapes : public RecursiveASTVisitor<Shapes> {
public:
  Shapes(ASTContext &ctx, EntityAt entityAt, std::vector<RecordEvidence> &out,
         std::vector<EnumEvidence> &enums)
      : ctx(ctx), entityAt(entityAt), out(out), enums(enums) {}

  bool VisitEnumDecl(EnumDecl *definition) {
    if (!definition->isCompleteDefinition())
      return true;
    const auto at = entityAt(*definition);
    if (!at)
      return true;
    std::optional<std::string> name;
    if (definition->getIdentifier())
      name = definition->getName().str();
    else if (const auto *alias = definition->getTypedefNameForAnonDecl())
      name = alias->getName().str();
    const auto type = definition->getIntegerType();
    EnumEvidence evidence{*at,
                          std::move(name),
                          static_cast<int64_t>(ctx.getTypeSize(type)),
                          type->isSignedIntegerType(),
                          {}};
    for (const auto *constant : definition->enumerators())
      evidence.constants.push_back({constant->getName().str(),
                                    llvm::toString(constant->getInitVal(), 10)});
    enums.push_back(std::move(evidence));
    return true;
  }

  bool VisitRecordDecl(RecordDecl *record) {
    if (record->isImplicit() || !record->isCompleteDefinition() ||
        !(record->isStruct() || record->isUnion()))
      return true;
    RecordEvidence shape{
        ctx.getSourceManager().getSpellingLoc(record->getBeginLoc()),
        0,
        0,
        0,
        nesting(record),
        0,
        layoutOf(ctx, record, entityAt),
        {}};
    for (const auto *field : record->fields()) {
      if (!field->isUnnamedBitfield())
        ++shape.members;
      if (field->isBitField())
        ++shape.bitFields;
      shape.pointers = std::max(shape.pointers, pointerLevels(field->getType()));
      shape.dimensions =
          std::max(shape.dimensions, arrayLevels(field->getType()));
      if (const auto *target = reachedRecord(field->getType()))
        shape.targets.push_back(
            {field->getIdentifier()
                 ? field->getLocation()
                 : field->getType()->getAsRecordDecl()->getBeginLoc(),
             target});
    }
    out.push_back(shape);
    return true;
  }

private:
  // TYPE_NESTING_DEPTH of a definition; a by-value cycle cannot occur in a
  // complete type.
  int64_t nesting(const RecordDecl *record) {
    record = record->getDefinition();
    if (const auto found = depths.find(record); found != depths.end())
      return found->second;
    int64_t deepest = 0;
    for (const auto *field : record->fields())
      if (const auto *inner = byValueRecord(field->getType()))
        deepest = std::max(deepest, nesting(inner));
    return depths[record] = 1 + deepest;
  }

  ASTContext &ctx;
  EntityAt entityAt;
  std::vector<RecordEvidence> &out;
  std::vector<EnumEvidence> &enums;
  llvm::DenseMap<const RecordDecl *, int64_t> depths;
};

} // namespace

void collectTypes(ASTContext &ctx, Decl &decl, EntityAt entityAt,
                  std::vector<RecordEvidence> &records,
                  std::vector<EnumEvidence> &enums) {
  Shapes(ctx, entityAt, records, enums).TraverseDecl(&decl);
}

} // namespace lcm
