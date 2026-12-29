#ifndef LCM_EFFECTIVE_AST_NODE_RULES_H
#define LCM_EFFECTIVE_AST_NODE_RULES_H

#include "clang/AST/DeclBase.h"
#include "clang/AST/Stmt.h"
#include "clang/AST/TypeLoc.h"
#include "clang/Basic/TypeTraits.h"

// ADR-090: the evaluation of every kind of statement, expression, written type
// and declaration that Clang (18.1.8, ADR-012) has. A kind without a rule here
// stops the build (the assertions at the end).
namespace lcm {

enum class StmtRule {
  // The children are evaluated like any other.
  Walk,
  // Neither a point nor anything inside it is evaluated.
  Skip,
  // `_Generic`, `__builtin_choose_expr`: only the selected side.
  Select,
  // A `DeclStmt`: by the declarations' rules.
  Declarations,
  // A `case` label: the statement; the constant is not evaluated.
  Case,
  // `sizeof` and the like.
  Trait,
  // An expression with a written type (casts, compound literal, `offsetof`,
  // `va_arg`): the type is inspected, the children are evaluated.
  Typed,
  // A call: a builtin may not evaluate its arguments.
  Call,
  // Not decided (ADR-090): something C does not execute this way (OpenMP, SEH,
  // Blocks, MS properties), an error recovery, or a kind C++ and Objective-C
  // input alone gives. The function's E values are unknown.
  Undecided,
  Unclassified,
};

constexpr StmtRule stmtRule(clang::Stmt::StmtClass kind) {
  using S = clang::Stmt;
  switch (kind) {
  case S::WhileStmtClass:
  case S::DoStmtClass:
  case S::ForStmtClass:
  case S::IfStmtClass:
  case S::SwitchStmtClass:
  case S::DefaultStmtClass:
  case S::CompoundStmtClass:
  case S::NullStmtClass:
  case S::LabelStmtClass:
  case S::GotoStmtClass:
  // ADR-019: like goto; the target expression is a child.
  case S::IndirectGotoStmtClass:
  case S::ContinueStmtClass:
  case S::BreakStmtClass:
  case S::ReturnStmtClass:
  // ADR-019: no point of their own; the operands are the children (an asm goto
  // label is an AddrLabelExpr child).
  case S::GCCAsmStmtClass:
  case S::MSAsmStmtClass:
  case S::AddrLabelExprClass:
  // ADR-020: the attributed statement is the only child.
  case S::AttributedStmtClass:
  // ADR-019 (Issue #76): the compound statement inside is evaluated.
  case S::StmtExprClass:
  case S::IntegerLiteralClass:
  case S::FloatingLiteralClass:
  case S::FixedPointLiteralClass:
  case S::CharacterLiteralClass:
  case S::StringLiteralClass:
  case S::ImaginaryLiteralClass:
  // C23 `true`, `false` and `nullptr`.
  case S::CXXBoolLiteralExprClass:
  case S::CXXNullPtrLiteralExprClass:
  case S::DeclRefExprClass:
  case S::ParenExprClass:
  case S::ParenListExprClass:
  case S::UnaryOperatorClass:
  case S::BinaryOperatorClass:
  case S::CompoundAssignOperatorClass:
  case S::ConditionalOperatorClass:
  case S::BinaryConditionalOperatorClass:
  case S::OpaqueValueExprClass:
  case S::ImplicitCastExprClass:
  case S::ArraySubscriptExprClass:
  case S::MatrixSubscriptExprClass:
  case S::ExtVectorElementExprClass:
  case S::MemberExprClass:
  case S::InitListExprClass:
  case S::DesignatedInitExprClass:
  case S::DesignatedInitUpdateExprClass:
  case S::NoInitExprClass:
  case S::ImplicitValueInitExprClass:
  case S::ConstantExprClass:
  case S::ExprWithCleanupsClass:
  // ADR-090: no point of their own.
  case S::AtomicExprClass:
  case S::ShuffleVectorExprClass:
  case S::ConvertVectorExprClass:
    return StmtRule::Walk;

  // `__func__`, `__builtin_types_compatible_p`, `__builtin_LINE` and the like.
  case S::PredefinedExprClass:
  case S::TypeTraitExprClass:
  case S::SourceLocExprClass:
    return StmtRule::Skip;

  case S::GenericSelectionExprClass:
  case S::ChooseExprClass:
    return StmtRule::Select;

  case S::DeclStmtClass:
    return StmtRule::Declarations;
  case S::CaseStmtClass:
    return StmtRule::Case;
  case S::UnaryExprOrTypeTraitExprClass:
    return StmtRule::Trait;

  case S::CStyleCastExprClass:
  case S::BuiltinBitCastExprClass:
  case S::CompoundLiteralExprClass:
  case S::OffsetOfExprClass:
  case S::VAArgExprClass:
    return StmtRule::Typed;

  case S::CallExprClass:
    return StmtRule::Call;

  // Error recovery.
  case S::RecoveryExprClass:
  case S::TypoExprClass:
  // Blocks, captured statements, SEH, OpenMP and MS properties.
  case S::BlockExprClass:
  case S::CapturedStmtClass:
  case S::SEHTryStmtClass:
  case S::SEHExceptStmtClass:
  case S::SEHFinallyStmtClass:
  case S::SEHLeaveStmtClass:
  case S::PseudoObjectExprClass:
  case S::MSPropertyRefExprClass:
  case S::MSPropertySubscriptExprClass:
  case S::MSDependentExistsStmtClass:
  case S::OMPCanonicalLoopClass:
  case S::OMPIteratorExprClass:
  case S::OMPArrayShapingExprClass:
  case S::OMPArraySectionExprClass:
#define STMT(Name, Parent)
#define ABSTRACT_STMT(Name)
#define OMPEXECUTABLEDIRECTIVE(Name, Parent) case S::Name##Class:
#include "clang/AST/StmtNodes.inc"
  // OpenCL.
  case S::AsTypeExprClass:
  // Objective-C.
  case S::ObjCArrayLiteralClass:
  case S::ObjCAtCatchStmtClass:
  case S::ObjCAtFinallyStmtClass:
  case S::ObjCAtSynchronizedStmtClass:
  case S::ObjCAtThrowStmtClass:
  case S::ObjCAtTryStmtClass:
  case S::ObjCAutoreleasePoolStmtClass:
  case S::ObjCAvailabilityCheckExprClass:
  case S::ObjCBoolLiteralExprClass:
  case S::ObjCBoxedExprClass:
  case S::ObjCBridgedCastExprClass:
  case S::ObjCDictionaryLiteralClass:
  case S::ObjCEncodeExprClass:
  case S::ObjCForCollectionStmtClass:
  case S::ObjCIndirectCopyRestoreExprClass:
  case S::ObjCIsaExprClass:
  case S::ObjCIvarRefExprClass:
  case S::ObjCMessageExprClass:
  case S::ObjCPropertyRefExprClass:
  case S::ObjCProtocolExprClass:
  case S::ObjCSelectorExprClass:
  case S::ObjCStringLiteralClass:
  case S::ObjCSubscriptRefExprClass:
  // C++.
  case S::ArrayInitIndexExprClass:
  case S::ArrayInitLoopExprClass:
  case S::ArrayTypeTraitExprClass:
  case S::CUDAKernelCallExprClass:
  case S::CXXAddrspaceCastExprClass:
  case S::CXXBindTemporaryExprClass:
  case S::CXXCatchStmtClass:
  case S::CXXConstCastExprClass:
  case S::CXXConstructExprClass:
  case S::CXXDefaultArgExprClass:
  case S::CXXDefaultInitExprClass:
  case S::CXXDeleteExprClass:
  case S::CXXDependentScopeMemberExprClass:
  case S::CXXDynamicCastExprClass:
  case S::CXXFoldExprClass:
  case S::CXXForRangeStmtClass:
  case S::CXXFunctionalCastExprClass:
  case S::CXXInheritedCtorInitExprClass:
  case S::CXXMemberCallExprClass:
  case S::CXXNewExprClass:
  case S::CXXNoexceptExprClass:
  case S::CXXOperatorCallExprClass:
  case S::CXXParenListInitExprClass:
  case S::CXXPseudoDestructorExprClass:
  case S::CXXReinterpretCastExprClass:
  case S::CXXRewrittenBinaryOperatorClass:
  case S::CXXScalarValueInitExprClass:
  case S::CXXStaticCastExprClass:
  case S::CXXStdInitializerListExprClass:
  case S::CXXTemporaryObjectExprClass:
  case S::CXXThisExprClass:
  case S::CXXThrowExprClass:
  case S::CXXTryStmtClass:
  case S::CXXTypeidExprClass:
  case S::CXXUnresolvedConstructExprClass:
  case S::CXXUuidofExprClass:
  case S::CoawaitExprClass:
  case S::ConceptSpecializationExprClass:
  case S::CoreturnStmtClass:
  case S::CoroutineBodyStmtClass:
  case S::CoyieldExprClass:
  case S::DependentCoawaitExprClass:
  case S::DependentScopeDeclRefExprClass:
  case S::ExpressionTraitExprClass:
  case S::FunctionParmPackExprClass:
  case S::GNUNullExprClass:
  case S::LambdaExprClass:
  case S::MaterializeTemporaryExprClass:
  case S::PackExpansionExprClass:
  case S::RequiresExprClass:
  case S::SYCLUniqueStableNameExprClass:
  case S::SizeOfPackExprClass:
  case S::SubstNonTypeTemplateParmExprClass:
  case S::SubstNonTypeTemplateParmPackExprClass:
  case S::UnresolvedLookupExprClass:
  case S::UnresolvedMemberExprClass:
  case S::UserDefinedLiteralClass:
    return StmtRule::Undecided;

  case S::NoStmtClass:
    break;
  }
  return StmtRule::Unclassified;
}

enum class TypeRule {
  // Nothing evaluated here: go on to the type written inside, if any.
  Inside,
  // A bound that is evaluated when it is not constant.
  VariableArray,
  Pointer,
  // A typedef use: the expression that defined it is not evaluated again.
  Alias,
  // `typeof(expression)`: evaluated when its type is variably modified.
  TypeofExpression,
  // `typeof(type)`: that type, as if written here.
  TypeofType,
  // Blocks, or a kind C++, Objective-C or OpenCL input alone gives.
  Undecided,
  Unclassified,
};

constexpr TypeRule typeRule(clang::TypeLoc::TypeLocClass kind) {
  using T = clang::TypeLoc;
  switch (kind) {
  case T::Qualified:
  case T::Adjusted:
  case T::Decayed:
  // ADR-020: an attribute (also one spelled by a macro) wraps the written type.
  case T::Attributed:
  case T::BTFTagAttributed:
  case T::MacroQualified:
  case T::Paren:
  case T::Elaborated:
  case T::Builtin:
  case T::Complex:
  case T::BitInt:
  case T::Atomic:
  case T::Vector:
  case T::ExtVector:
  case T::ConstantMatrix:
  case T::Record:
  case T::Enum:
  case T::ConstantArray:
  case T::IncompleteArray:
  case T::FunctionProto:
  case T::FunctionNoProto:
  // `__auto_type`, C23 `auto`: the initializer is evaluated by the declaration.
  case T::Auto:
    return TypeRule::Inside;
  case T::VariableArray:
    return TypeRule::VariableArray;
  case T::Pointer:
    return TypeRule::Pointer;
  case T::Typedef:
    return TypeRule::Alias;
  case T::TypeOfExpr:
    return TypeRule::TypeofExpression;
  case T::TypeOf:
    return TypeRule::TypeofType;
  case T::BlockPointer:
  case T::Decltype:
  case T::DeducedTemplateSpecialization:
  case T::DependentAddressSpace:
  case T::DependentBitInt:
  case T::DependentName:
  case T::DependentSizedArray:
  case T::DependentSizedExtVector:
  case T::DependentSizedMatrix:
  case T::DependentTemplateSpecialization:
  case T::DependentVector:
  case T::InjectedClassName:
  case T::LValueReference:
  case T::MemberPointer:
  case T::ObjCInterface:
  case T::ObjCObject:
  case T::ObjCObjectPointer:
  case T::ObjCTypeParam:
  case T::PackExpansion:
  case T::Pipe:
  case T::RValueReference:
  case T::SubstTemplateTypeParm:
  case T::SubstTemplateTypeParmPack:
  case T::TemplateSpecialization:
  case T::TemplateTypeParm:
  case T::UnaryTransform:
  case T::UnresolvedUsing:
  case T::Using:
    return TypeRule::Undecided;
  }
  return TypeRule::Unclassified;
}

enum class DeclRule {
  Variable,
  Typedef,
  Record,
  // A member of a structure or union.
  Field,
  // Nothing evaluated: a function or enum declaration, a static assertion, a
  // `__label__`.
  Nothing,
  Undecided,
  Unclassified,
};

constexpr DeclRule declRule(clang::Decl::Kind kind) {
  using D = clang::Decl;
  switch (kind) {
  case D::Var:
  case D::ParmVar:
    return DeclRule::Variable;
  case D::Typedef:
    return DeclRule::Typedef;
  case D::Record:
    return DeclRule::Record;
  case D::Field:
    return DeclRule::Field;
  case D::Function:
  case D::Enum:
  case D::EnumConstant:
  case D::StaticAssert:
  case D::Label:
  case D::Empty:
  case D::IndirectField:
    return DeclRule::Nothing;
  case D::AccessSpec:
  case D::Binding:
  case D::Block:
  case D::BuiltinTemplate:
  case D::CXXConstructor:
  case D::CXXConversion:
  case D::CXXDeductionGuide:
  case D::CXXDestructor:
  case D::CXXMethod:
  case D::CXXRecord:
  case D::Captured:
  case D::ClassTemplate:
  case D::ClassTemplatePartialSpecialization:
  case D::ClassTemplateSpecialization:
  case D::Concept:
  case D::ConstructorUsingShadow:
  case D::Decomposition:
  case D::Export:
  case D::ExternCContext:
  case D::FileScopeAsm:
  case D::Friend:
  case D::FriendTemplate:
  case D::FunctionTemplate:
  case D::HLSLBuffer:
  case D::ImplicitConceptSpecialization:
  case D::ImplicitParam:
  case D::Import:
  case D::LifetimeExtendedTemporary:
  case D::LinkageSpec:
  case D::MSGuid:
  case D::MSProperty:
  case D::Namespace:
  case D::NamespaceAlias:
  case D::NonTypeTemplateParm:
  case D::OMPAllocate:
  case D::OMPCapturedExpr:
  case D::OMPDeclareMapper:
  case D::OMPDeclareReduction:
  case D::OMPRequires:
  case D::OMPThreadPrivate:
  case D::ObjCAtDefsField:
  case D::ObjCCategory:
  case D::ObjCCategoryImpl:
  case D::ObjCCompatibleAlias:
  case D::ObjCImplementation:
  case D::ObjCInterface:
  case D::ObjCIvar:
  case D::ObjCMethod:
  case D::ObjCProperty:
  case D::ObjCPropertyImpl:
  case D::ObjCProtocol:
  case D::ObjCTypeParam:
  case D::PragmaComment:
  case D::PragmaDetectMismatch:
  case D::RequiresExprBody:
  case D::TemplateParamObject:
  case D::TemplateTemplateParm:
  case D::TemplateTypeParm:
  case D::TopLevelStmt:
  case D::TranslationUnit:
  case D::TypeAlias:
  case D::TypeAliasTemplate:
  case D::UnnamedGlobalConstant:
  case D::UnresolvedUsingIfExists:
  case D::UnresolvedUsingTypename:
  case D::UnresolvedUsingValue:
  case D::Using:
  case D::UsingDirective:
  case D::UsingEnum:
  case D::UsingPack:
  case D::UsingShadow:
  case D::VarTemplate:
  case D::VarTemplatePartialSpecialization:
  case D::VarTemplateSpecialization:
    return DeclRule::Undecided;
  }
  return DeclRule::Unclassified;
}

// The kinds of `sizeof` and its like.
enum class TraitRule {
  // Evaluates its operand only when that is variably modified.
  SizeOf,
  // Evaluates nothing.
  Nothing,
  // OpenMP, OpenCL and C++ alone.
  Undecided,
  Unclassified,
};

constexpr TraitRule traitRule(clang::UnaryExprOrTypeTrait kind) {
  switch (kind) {
  case clang::UETT_SizeOf:
    return TraitRule::SizeOf;
  case clang::UETT_AlignOf:
  case clang::UETT_PreferredAlignOf:
  case clang::UETT_VectorElements:
    return TraitRule::Nothing;
  case clang::UETT_VecStep:
  case clang::UETT_OpenMPRequiredSimdAlign:
  case clang::UETT_DataSizeOf:
    return TraitRule::Undecided;
  }
  return TraitRule::Unclassified;
}

// Every kind has a rule.
#define STMT(Name, Parent)                                                     \
  static_assert(stmtRule(clang::Stmt::Name##Class) != StmtRule::Unclassified,  \
                #Name " has no evaluation rule (ADR-090)");
#define ABSTRACT_STMT(Name)
#include "clang/AST/StmtNodes.inc"

#define ABSTRACT_TYPELOC(Class, Base)
#define TYPELOC(Class, Base)                                                   \
  static_assert(typeRule(clang::TypeLoc::Class) != TypeRule::Unclassified,     \
                #Class " has no evaluation rule (ADR-090)");
#include "clang/AST/TypeLocNodes.def"

#define DECL(Class, Base)                                                      \
  static_assert(declRule(clang::Decl::Class) != DeclRule::Unclassified,        \
                #Class " has no evaluation rule (ADR-090)");
#define ABSTRACT_DECL(Class)
#include "clang/AST/DeclNodes.inc"

#define UNARY_EXPR_OR_TYPE_TRAIT(Spelling, Name, Key)                          \
  static_assert(traitRule(clang::UETT_##Name) != TraitRule::Unclassified,      \
                #Name " has no evaluation rule (ADR-090)");
#define CXX11_UNARY_EXPR_OR_TYPE_TRAIT(Spelling, Name, Key)                    \
  UNARY_EXPR_OR_TYPE_TRAIT(Spelling, Name, Key)
#include "clang/Basic/TokenKinds.def"

} // namespace lcm
#endif
