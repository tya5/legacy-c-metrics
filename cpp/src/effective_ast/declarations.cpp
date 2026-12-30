#include "effective_ast/declarations.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/AST/RecursiveASTVisitor.h"
#include "clang/AST/Type.h"
#include "clang/Basic/SourceManager.h"

namespace lcm {
namespace {

using namespace clang;

// A built-in integer type that is not `_Bool`; `char` is one, an enum is not.
bool integerType(QualType type) {
  const auto *builtin = type.getCanonicalType()->getAs<BuiltinType>();
  return builtin && builtin->isInteger() &&
         builtin->getKind() != BuiltinType::Bool;
}

// Is one of the eight fixed-width names in the typedef chain of `type`, from
// the type as written down through each typedef's underlying type?
bool fixedWidthChain(QualType type) {
  while (const auto *typedefType = type->getAs<TypedefType>()) {
    const auto name = typedefType->getDecl()->getName();
    for (const char *fixed : {"int8_t", "int16_t", "int32_t", "int64_t",
                              "uint8_t", "uint16_t", "uint32_t", "uint64_t"})
      if (name == fixed)
        return true;
    type = typedefType->getDecl()->getUnderlyingType();
  }
  return false;
}

class Declarations : public RecursiveASTVisitor<Declarations> {
public:
  Declarations(ASTContext &ctx, std::vector<IntegerDeclaration> &out,
               std::vector<const VarDecl *> &externs)
      : ctx(ctx), out(out), externs(externs) {}

  bool VisitVarDecl(VarDecl *var) {
    // The parameters are those of function declarations (VisitFunctionDecl).
    if (var->isImplicit() || llvm::isa<ParmVarDecl>(var))
      return true;
    note(*var);
    if (var->isThisDeclarationADefinition(ctx) == VarDecl::DeclarationOnly &&
        var->hasExternalFormalLinkage())
      externs.push_back(var);
    return true;
  }

  bool VisitFieldDecl(FieldDecl *field) {
    if (!field->isImplicit() && !field->isUnnamedBitfield())
      note(*field);
    return true;
  }

  bool VisitFunctionDecl(FunctionDecl *fn) {
    if (!fn->isImplicit())
      for (const auto *param : fn->parameters())
        note(*param);
    return true;
  }

private:
  void note(const DeclaratorDecl &decl) {
    // The type as written (an array parameter is not yet a pointer), by the
    // element type of an array, with the typedefs of the element kept.
    const auto *written = decl.getTypeSourceInfo();
    const auto type = ctx.getBaseElementType(written ? written->getType()
                                                      : decl.getType());
    if (integerType(type))
      out.push_back({ctx.getSourceManager().getExpansionLoc(decl.getLocation()),
                     fixedWidthChain(type)});
  }

  ASTContext &ctx;
  std::vector<IntegerDeclaration> &out;
  std::vector<const VarDecl *> &externs;
};

} // namespace

void collectDeclarations(ASTContext &ctx, Decl &decl,
                         std::vector<IntegerDeclaration> &integers,
                         std::vector<const VarDecl *> &externs) {
  Declarations(ctx, integers, externs).TraverseDecl(&decl);
}

} // namespace lcm
