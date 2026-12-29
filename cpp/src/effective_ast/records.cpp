#include "effective_ast/records.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/AST/RecordLayout.h"
#include "clang/AST/RecursiveASTVisitor.h"
#include "clang/Basic/SourceManager.h"

#include "llvm/ADT/DenseMap.h"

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

// ADR-080. The unit had no error, so the definition is complete and valid.
RecordLayout layoutOf(const ASTContext &ctx, const RecordDecl *record) {
  const auto &layout = ctx.getASTRecordLayout(record);
  RecordLayout result{layout.getSize().getQuantity(),
                      layout.getAlignment().getQuantity(),
                      {}};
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
         static_cast<int64_t>(size), field->isBitField()});
  }
  return result;
}

class Shapes : public RecursiveASTVisitor<Shapes> {
public:
  Shapes(ASTContext &ctx, std::vector<RecordEvidence> &out)
      : ctx(ctx), out(out) {}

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
        layoutOf(ctx, record),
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
  std::vector<RecordEvidence> &out;
  llvm::DenseMap<const RecordDecl *, int64_t> depths;
};

} // namespace

void collectRecords(ASTContext &ctx, Decl &decl,
                    std::vector<RecordEvidence> &out) {
  Shapes(ctx, out).TraverseDecl(&decl);
}

} // namespace lcm
