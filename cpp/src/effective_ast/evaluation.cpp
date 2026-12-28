#include "effective_ast/evaluation.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/AST/DeclCXX.h"
#include "clang/AST/Expr.h"
#include "clang/AST/Stmt.h"
#include "clang/AST/TypeLoc.h"
#include "clang/Basic/Builtins.h"
#include "clang/Basic/SourceManager.h"
#include "llvm/ADT/DenseMap.h"
#include "llvm/ADT/DenseSet.h"
#include "llvm/ADT/SmallVector.h"

#include <algorithm>
#include <set>
#include <string>

namespace lcm {
namespace {

using namespace clang;

// ADR-064: `&` `|` `^` `<<` `>>` and their compound assignments. Not `&&`,
// `||`, and not the unary operators.
bool bitwiseOperator(BinaryOperatorKind kind) {
  switch (kind) {
  case BO_And:
  case BO_Or:
  case BO_Xor:
  case BO_Shl:
  case BO_Shr:
  case BO_AndAssign:
  case BO_OrAssign:
  case BO_XorAssign:
  case BO_ShlAssign:
  case BO_ShrAssign:
    return true;
  default:
    return false;
  }
}

using Worklist = llvm::SmallVector<const Stmt *, 32>;

void collectPoint(const Stmt &stmt, std::vector<EvaluatedPoint> &points) {
  const auto emit = [&](llvm::StringRef kind, SourceLocation at) {
    points.push_back({kind, at});
  };
  if (const auto *s = llvm::dyn_cast<IfStmt>(&stmt))
    emit("if", s->getIfLoc());
  else if (const auto *s = llvm::dyn_cast<ForStmt>(&stmt))
    emit("for", s->getForLoc());
  else if (const auto *s = llvm::dyn_cast<WhileStmt>(&stmt))
    emit("while", s->getWhileLoc());
  else if (const auto *s = llvm::dyn_cast<DoStmt>(&stmt))
    emit("do", s->getDoLoc());
  else if (const auto *s = llvm::dyn_cast<CaseStmt>(&stmt))
    emit("case", s->getCaseLoc());
  else if (const auto *s = llvm::dyn_cast<DefaultStmt>(&stmt))
    emit("default", s->getDefaultLoc());
  else if (const auto *s = llvm::dyn_cast<AbstractConditionalOperator>(&stmt))
    emit("conditional", s->getQuestionLoc());
  else if (const auto *s = llvm::dyn_cast<BinaryOperator>(&stmt)) {
    if (s->getOpcode() == BO_LAnd)
      emit("logical_and", s->getOperatorLoc());
    else if (s->getOpcode() == BO_LOr)
      emit("logical_or", s->getOperatorLoc());
  }
}

// AST children of selection forms include syntax that is not evaluated. Both
// the point walk and the detection-only walk must follow only the chosen arm.
const Expr *selectedAlternative(const Stmt &stmt) {
  if (const auto *generic = llvm::dyn_cast<GenericSelectionExpr>(&stmt))
    return generic->getResultExpr();
  if (const auto *choose = llvm::dyn_cast<ChooseExpr>(&stmt))
    return choose->getChosenSubExpr();
  return nullptr;
}

bool ordinaryExpressionLeaf(const Stmt &stmt) {
  return llvm::isa<DeclRefExpr, IntegerLiteral, FloatingLiteral,
                   CharacterLiteral, StringLiteral>(&stmt);
}

bool hasNoWrittenTypeOrExpressionChildren(const Stmt &stmt) {
  // Only known terminal syntax. An empty children() range alone does not
  // prove this: some AST nodes carry a separate TypeSourceInfo or bound.
  return ordinaryExpressionLeaf(stmt) || llvm::isa<AddrLabelExpr>(&stmt);
}

// Deliberate allow-list: walking the children of new/extension nodes may
// remain useful evidence but cannot by itself establish coverage.
bool ordinaryChildren(const Stmt &s) {
  return ordinaryExpressionLeaf(s) ||
         llvm::isa<CompoundStmt, NullStmt, LabelStmt, IfStmt, SwitchStmt,
                   DefaultStmt, ForStmt, WhileStmt, DoStmt, GotoStmt,
                   // ADR-019: like goto; the target expression is a child.
                   IndirectGotoStmt, ContinueStmt, BreakStmt, ReturnStmt,
                   ImaginaryLiteral, ParenExpr, UnaryOperator, BinaryOperator,
                   AbstractConditionalOperator, OpaqueValueExpr,
                   ImplicitCastExpr, CallExpr, ArraySubscriptExpr, MemberExpr,
                   InitListExpr, ImplicitValueInitExpr, ConstantExpr,
                   // ADR-019: no decision point of their own; the operand
                   // expressions are the children and are counted as usual.
                   // An asm goto label is an AddrLabelExpr child.
                   GCCAsmStmt, MSAsmStmt, AddrLabelExpr,
                   // ADR-020: attributes have no point; the attributed
                   // statement is the only child.
                   AttributedStmt,
                   // ADR-019 (Issue #76): the compound statement inside is
                   // evaluated like any statement; the expression itself
                   // is no point.
                   StmtExpr>(&s);
}

// ADR-041: whether `child` is a body of the control statement `control` (one
// level deeper than it); its heading (initialisation, condition, increment)
// is at its own level, so a statement expression there is as deep as the body.
bool isBody(const Stmt &control, const Stmt &child) {
  if (const auto *s = llvm::dyn_cast<IfStmt>(&control))
    return &child == s->getThen() || &child == s->getElse();
  if (const auto *s = llvm::dyn_cast<SwitchStmt>(&control))
    return &child == s->getBody();
  if (const auto *s = llvm::dyn_cast<WhileStmt>(&control))
    return &child == s->getBody();
  if (const auto *s = llvm::dyn_cast<DoStmt>(&control))
    return &child == s->getBody();
  if (const auto *s = llvm::dyn_cast<ForStmt>(&control))
    return &child == s->getBody();
  return false;
}

// A builtin call whose arguments Clang never evaluates (__builtin_constant_p,
// __builtin_object_size, ...). Other builtin calls evaluate their arguments
// like any call.
bool unevaluatedArguments(const ASTContext &ctx, const Stmt &stmt) {
  const auto *call = llvm::dyn_cast<CallExpr>(&stmt);
  if (!call)
    return false;
  const auto id = call->getBuiltinCallee();
  return id && ctx.BuiltinInfo.isUnevaluated(id);
}

enum class TypeUse {
  Declaration,
  Sizeof,
  DetectionOnly,
  OptionalSizeofOperand
};

// ADR-046/055: the name a call's callee expression names (`f`, `(f)`,
// `(*f)`), or null.
const DeclRefExpr *calleeName(const CallExpr &call) {
  const auto *callee = call.getCallee()->IgnoreParenImpCasts();
  while (const auto *op = llvm::dyn_cast<UnaryOperator>(callee)) {
    if (op->getOpcode() != UO_Deref)
      break;
    callee = op->getSubExpr()->IgnoreParenImpCasts();
  }
  return llvm::dyn_cast<DeclRefExpr>(callee);
}

class Walker {
public:
  Walker(const Decl &decl, const RegisterPatterns &registers)
      : ctx(decl.getASTContext()), sm(ctx.getSourceManager()),
        fallback(decl.getLocation()), registers(registers) {}

  FunctionEvaluation evaluate(const FunctionDecl &fn) {
    result.points.push_back({"base", fn.getLocation()});
    Worklist pending{fn.getBody()};
    const auto first = pending.size();
    inspectType(fn.getTypeSourceInfo(), fn.getLocation(),
                TypeUse::DetectionOnly, pending);
    for (const auto *param : fn.parameters()) {
      inspectType(param->getTypeSourceInfo(), param->getLocation(),
                  TypeUse::Declaration, pending);
    }
    std::reverse(pending.begin() + first, pending.end());
    llvm::DenseSet<const Stmt *> visited;
    // ADR-041: the level of each pending statement, the number of control
    // statements around it, each statement expression counting as one (ADR-019
    // supplement); absent is 0 (the body and the declarator's bounds). A
    // control statement at level k has depth k + 1.
    llvm::DenseMap<const Stmt *, int64_t> around;
    while (!pending.empty()) {
      const auto *stmt = pending.pop_back_val();
      if (!stmt || !visited.insert(stmt).second)
        continue;
      collectPoint(*stmt, result.points);
      countAccess(*stmt);
      collectAccess(*stmt);
      const auto level = around.lookup(stmt);
      const bool control =
          llvm::isa<IfStmt, SwitchStmt, WhileStmt, DoStmt, ForStmt>(stmt);
      if (control)
        result.nesting = std::max(result.nesting, level + 1);
      const auto firstChild = pending.size();
      appendEvaluatedChildren(*stmt, pending);
      for (auto i = firstChild; i < pending.size(); ++i)
        if (const auto *child = pending[i])
          around.try_emplace(child, llvm::isa<StmtExpr>(stmt) ||
                                            (control && isBody(*stmt, *child))
                                        ? level + 1
                                        : level);
      // An `else if` continues the chain at the level of its `if`.
      if (const auto *branch = llvm::dyn_cast<IfStmt>(stmt))
        if (const auto *otherwise =
                llvm::dyn_cast_or_null<IfStmt>(branch->getElse()))
          around[otherwise] = level;
      std::reverse(pending.begin() + firstChild, pending.end());
    }
    // ADR-055: a local `static` initializer runs before the program starts,
    // not on entry, but the function's code names what it references.
    for (const auto *init : staticInitializers) {
      auto references = Walker(fn, registers).references(*init);
      result.references.insert(result.references.end(), references.begin(),
                               references.end());
    }
    return std::move(result);
  }

  // ADR-055: the references of an expression that is not on a function's
  // evaluated tree (an initializer of static storage).
  std::vector<SymbolReference> references(const Expr &init) {
    Worklist pending{&init};
    llvm::DenseSet<const Stmt *> visited;
    while (!pending.empty()) {
      const auto *stmt = pending.pop_back_val();
      if (!stmt || !visited.insert(stmt).second)
        continue;
      countAccess(*stmt);
      const auto firstChild = pending.size();
      appendEvaluatedChildren(*stmt, pending);
      std::reverse(pending.begin() + firstChild, pending.end());
    }
    return std::move(result.references);
  }

private:
  // ADR-044: what one evaluated expression adds to the three counts.
  void countAccess(const Stmt &stmt) {
    if (const auto *op = llvm::dyn_cast<BinaryOperator>(&stmt)) {
      if (op->isAssignmentOp())
        ++result.mutations;
      if (bitwiseOperator(op->getOpcode()))
        ++result.bitwise;
    } else if (const auto *op = llvm::dyn_cast<UnaryOperator>(&stmt)) {
      if (op->isIncrementDecrementOp())
        ++result.mutations;
      else if (op->getOpcode() == UO_Not)
        ++result.bitwise;
      // Through a function pointer `(*fp)(x)` is the call `fp(x)`.
      else if (op->getOpcode() == UO_Deref && !op->getType()->isFunctionType())
        ++result.dereferences;
    } else if (const auto *member = llvm::dyn_cast<MemberExpr>(&stmt)) {
      if (member->isArrow())
        ++result.dereferences;
    } else if (const auto *subscript =
                   llvm::dyn_cast<ArraySubscriptExpr>(&stmt)) {
      // An array operand reaches the subscript decayed to a pointer.
      const auto *base = subscript->getBase();
      const auto *cast = llvm::dyn_cast<ImplicitCastExpr>(base);
      if (!(cast && cast->getCastKind() == CK_ArrayToPointerDecay) &&
          base->getType()->isPointerType())
        ++result.dereferences;
    } else if (const auto *ref = llvm::dyn_cast<DeclRefExpr>(&stmt)) {
      if (const auto *var = llvm::dyn_cast<VarDecl>(ref->getDecl())) {
        if (var->hasGlobalStorage() && !var->isStaticLocal()) {
          ++result.globalAccesses;
          result.references.push_back({var, SymbolUse::Data});
        }
      } else if (const auto *fn =
                     llvm::dyn_cast<FunctionDecl>(ref->getDecl())) {
        // ADR-055: a function named other than as a direct call's callee.
        if (!callees.contains(ref) && !fn->getName().starts_with("__builtin_"))
          result.references.push_back({fn, SymbolUse::Address});
      }
    } else if (const auto *call = llvm::dyn_cast<CallExpr>(&stmt)) {
      // ADR-046: `(*f)(x)` names `f` as `f(x)` does.
      if (const auto *callee = call->getDirectCallee()) {
        if (const auto *name = calleeName(*call);
            name && name->getDecl() == callee)
          callees.insert(name);
        result.named.push_back({callee, call->getBeginLoc()});
        if (!callee->getName().starts_with("__builtin_"))
          result.calls.push_back(callee);
      } else {
        ++result.indirectCalls;
      }
    }
  }

  // ADR-065: the access one evaluated expression makes, kept when its target
  // is volatile or at a fixed address.
  void collectAccess(const Stmt &stmt) {
    const Expr *target = nullptr;
    auto kind = AccessKind::Read;
    if (const auto *cast = llvm::dyn_cast<ImplicitCastExpr>(&stmt)) {
      if (cast->getCastKind() == CK_LValueToRValue)
        target = cast->getSubExpr();
    } else if (const auto *op = llvm::dyn_cast<BinaryOperator>(&stmt)) {
      if (op->getOpcode() == BO_Assign) {
        target = op->getLHS();
        kind = AccessKind::Write;
      } else if (op->isCompoundAssignmentOp()) {
        target = op->getLHS();
        kind = AccessKind::ReadWrite;
      }
    } else if (const auto *op = llvm::dyn_cast<UnaryOperator>(&stmt)) {
      if (op->isIncrementDecrementOp()) {
        target = op->getSubExpr();
        kind = AccessKind::ReadWrite;
      }
    }
    if (!target)
      return;
    const bool isVolatile = target->getType().isVolatileQualified();
    auto match = registerMatch(*target);
    if (isVolatile || match)
      result.accesses.push_back({target, kind, isVolatile, std::move(match)});
  }

  // ADR-065, ADR-071: why the target's object is a register, if it is. The
  // walk goes from the target through `.` and `->` (to the left operand), a
  // subscript (to its pointer or array operand), unary `*` (to its operand)
  // and a pointer-typed `+` or `-` (to its pointer operand, whatever the other
  // one is), parentheses and casts removed. It is at a fixed address when it
  // reaches an integer constant expression; else of a registered type when an
  // expression on the way (each parenthesis and cast included) is of a type
  // with a name a `register_types` pattern matches (for the left operand of
  // `->`, the type it points to); else a registered variable when it ends at a
  // variable a `register_variables` pattern matches. An access to a pointer's
  // own value (no step taken, the target a pointer) is neither of the two
  // (ADR-071 supplement).
  std::optional<RegisterMatch> registerMatch(const Expr &target) const {
    std::set<std::string> typeNames;
    const auto passed = [&](const Expr *at, bool pointee) {
      for (;;) {
        if (!pointee)
          namesOf(at->getType(), typeNames);
        else if (const auto *pointer = at->getType()->getAs<PointerType>())
          namesOf(pointer->getPointeeType(), typeNames);
        if (const auto *paren = llvm::dyn_cast<ParenExpr>(at))
          at = paren->getSubExpr();
        else if (const auto *cast = llvm::dyn_cast<CastExpr>(at))
          at = cast->getSubExpr();
        else
          return;
      }
    };
    const Expr *at = &target;
    bool pointee = false;
    bool stepped = false;
    for (;;) {
      if (at != &target)
        stepped = true;
      passed(at, pointee);
      pointee = false;
      at = at->IgnoreParenCasts();
      if (const auto *member = llvm::dyn_cast<MemberExpr>(at)) {
        pointee = member->isArrow();
        at = member->getBase();
      } else if (const auto *subscript = llvm::dyn_cast<ArraySubscriptExpr>(at))
        at = subscript->getBase();
      else if (const auto *op = llvm::dyn_cast<UnaryOperator>(at);
               op && op->getOpcode() == UO_Deref)
        at = op->getSubExpr();
      else if (const auto *arithmetic = llvm::dyn_cast<BinaryOperator>(at);
               arithmetic && arithmetic->isAdditiveOp() &&
               arithmetic->getType()->isPointerType())
        at = arithmetic->getLHS()->getType()->isPointerType()
                 ? arithmetic->getLHS()
                 : arithmetic->getRHS();
      else
        break;
    }
    if (at->isIntegerConstantExpr(ctx))
      return RegisterMatch{RegisterRule::Address, std::nullopt};
    if (!stepped && target.getType()->isPointerType())
      return std::nullopt;
    for (const auto &pattern : registers.types)
      for (const auto &name : typeNames)
        if (matchesPattern(pattern, name))
          return RegisterMatch{RegisterRule::Type, pattern};
    if (const auto *reference = llvm::dyn_cast<DeclRefExpr>(at))
      if (const auto *variable = llvm::dyn_cast<VarDecl>(reference->getDecl()))
        for (const auto &pattern : registers.variables)
          if (matchesPattern(pattern, variable->getName()))
            return RegisterMatch{RegisterRule::Variable, pattern};
    return std::nullopt;
  }

  // ADR-071: the names of `type`: the typedef names of its sugar and the tag
  // of the structure or union it is, qualifiers aside.
  static void namesOf(QualType type, std::set<std::string> &names) {
    for (const auto *step = type.getTypePtr();;) {
      if (const auto *alias = llvm::dyn_cast<TypedefType>(step))
        names.insert(alias->getDecl()->getName().str());
      const auto next = step->getLocallyUnqualifiedSingleStepDesugaredType();
      if (next.getTypePtr() == step)
        break;
      step = next.getTypePtr();
    }
    if (const auto *record = type->getAsRecordDecl();
        record && record->getIdentifier())
      names.insert(record->getName().str());
  }

  void note(EvaluationUncertainty reason, SourceLocation at) {
    result.issues.push_back(
        {reason, sm.getExpansionLoc(at.isValid() ? at : fallback)});
  }

  void inspectType(const TypeSourceInfo *info, SourceLocation at, TypeUse use,
                   Worklist &pending) {
    if (!info) {
      note(EvaluationUncertainty::UnsupportedType, at);
      return;
    }
    bool behindPointer = false;
    // Inspect only the written declarator spine, not a canonical type or any
    // type reached through an alias or a nested prototype's parameters.
    for (auto loc = info->getTypeLoc(); loc; loc = loc.getNextTypeLoc()) {
      if (auto array = loc.getAs<VariableArrayTypeLoc>()) {
        const auto *size = array.getSizeExpr();
        const auto bracket = array.getLBracketLoc();
        if (!size || bracket.isInvalid()) {
          note(EvaluationUncertainty::UnsupportedType, at);
          continue;
        }
        // A fixed dimension around a VLA may itself have VariableArrayType.
        if (size->isIntegerConstantExpr(ctx))
          continue;
        if ((use == TypeUse::Sizeof && behindPointer) ||
            use == TypeUse::OptionalSizeofOperand)
          note(EvaluationUncertainty::OptionalSizeofBound, bracket);
        else if (use == TypeUse::Sizeof || use == TypeUse::Declaration)
          pending.push_back(size);
        else
          note(EvaluationUncertainty::UnsupportedType, bracket);
      } else if (loc.getAs<PointerTypeLoc>()) {
        behindPointer = true;
      } else if (loc.getAs<TypedefTypeLoc>()) {
        // A typedef use never evaluates the expression that defined it again.
        break;
      } else if (!(loc.getAs<AdjustedTypeLoc>() ||
                   // ADR-020: an attribute (also one spelled by a macro)
                   // wraps the written type it applies to.
                   loc.getAs<AttributedTypeLoc>() ||
                   loc.getAs<MacroQualifiedTypeLoc>() ||
                   loc.getAs<DecayedTypeLoc>() ||
                   loc.getAs<QualifiedTypeLoc>() || loc.getAs<ParenTypeLoc>() ||
                   loc.getAs<BuiltinTypeLoc>() ||
                   loc.getAs<ElaboratedTypeLoc>() ||
                   loc.getAs<RecordTypeLoc>() || loc.getAs<EnumTypeLoc>() ||
                   loc.getAs<ConstantArrayTypeLoc>() ||
                   loc.getAs<IncompleteArrayTypeLoc>() ||
                   loc.getAs<FunctionProtoTypeLoc>() ||
                   loc.getAs<FunctionNoProtoTypeLoc>())) {
        note(EvaluationUncertainty::UnsupportedType,
             loc.getBeginLoc().isValid() ? loc.getBeginLoc() : at);
        break;
      }
    }
  }

  void appendDeclarationChildren(const DeclStmt &stmt, TypeUse use,
                                 Worklist &pending) {
    for (const auto *decl : stmt.decls()) {
      if (auto *var = llvm::dyn_cast<VarDecl>(decl)) {
        inspectType(var->getTypeSourceInfo(), var->getLocation(), use, pending);
        // A static-storage initializer does not run on function entry.
        if (const auto *init = var->getInit(); init && var->hasLocalStorage())
          pending.push_back(init);
        else if (init && use == TypeUse::Declaration)
          staticInitializers.push_back(init);
      } else if (auto *alias = llvm::dyn_cast<TypedefDecl>(decl)) {
        inspectType(alias->getTypeSourceInfo(), alias->getLocation(), use,
                    pending);
      } else if (const auto *record = llvm::dyn_cast<RecordDecl>(decl)) {
        appendRecordChildren(*record, use, pending);
      } else if (!llvm::isa<FunctionDecl, EnumDecl, StaticAssertDecl>(decl)) {
        note(EvaluationUncertainty::UnsupportedDeclaration,
             decl->getLocation());
      }
    }
  }

  // ADR-019: a block-scope struct or union declaration has no decision point.
  // Its member types are inspected like any declared type, so a (GNU)
  // variably modified member still has its bound evaluated and counted.
  void appendRecordChildren(const RecordDecl &record, TypeUse use,
                            Worklist &pending) {
    for (const auto *member : record.decls()) {
      if (const auto *field = llvm::dyn_cast<FieldDecl>(member))
        inspectType(field->getTypeSourceInfo(), field->getLocation(), use,
                    pending);
      else if (const auto *nested = llvm::dyn_cast<RecordDecl>(member))
        appendRecordChildren(*nested, use, pending);
      else if (!llvm::isa<IndirectFieldDecl, EnumDecl, StaticAssertDecl>(
                   member))
        note(EvaluationUncertainty::UnsupportedDeclaration,
             member->getLocation());
    }
  }

  void scanUnevaluatedOperand(const Expr &expr) {
    // Normally none of this tree is evaluated (a sizeof operand, an argument
    // of __builtin_constant_p). Detect newly written VLA bounds whose value
    // cannot affect the result, without counting ordinary ?:, && or || in
    // the operand. Do not follow alias-use types.
    Worklist pending{&expr};
    llvm::DenseSet<const Stmt *> visited;
    while (!pending.empty()) {
      const auto *stmt = pending.pop_back_val();
      if (!stmt || !visited.insert(stmt).second)
        continue;
      if (const auto *trait = llvm::dyn_cast<UnaryExprOrTypeTraitExpr>(stmt)) {
        if (trait->getKind() == UETT_SizeOf) {
          if (trait->isArgumentType())
            inspectType(trait->getArgumentTypeInfo(), trait->getOperatorLoc(),
                        TypeUse::OptionalSizeofOperand, pending);
          else
            pending.push_back(trait->getArgumentExpr());
        }
        continue;
      }
      if (hasNoWrittenTypeOrExpressionChildren(*stmt))
        continue;
      if (const auto *selected = selectedAlternative(*stmt)) {
        pending.push_back(selected);
        continue;
      }
      if (const auto *label = llvm::dyn_cast<CaseStmt>(stmt)) {
        pending.push_back(label->getSubStmt());
        continue;
      }
      if (const auto *decls = llvm::dyn_cast<DeclStmt>(stmt)) {
        appendDeclarationChildren(*decls, TypeUse::OptionalSizeofOperand,
                                  pending);
        continue;
      }
      if (const auto *cast = llvm::dyn_cast<ExplicitCastExpr>(stmt)) {
        inspectType(cast->getTypeInfoAsWritten(), cast->getExprLoc(),
                    TypeUse::OptionalSizeofOperand, pending);
      } else if (const auto *literal =
                     llvm::dyn_cast<CompoundLiteralExpr>(stmt)) {
        inspectType(literal->getTypeSourceInfo(), literal->getExprLoc(),
                    TypeUse::OptionalSizeofOperand, pending);
      } else if (const auto *offset = llvm::dyn_cast<OffsetOfExpr>(stmt)) {
        inspectType(offset->getTypeSourceInfo(), offset->getOperatorLoc(),
                    TypeUse::OptionalSizeofOperand, pending);
      } else if (const auto *arg = llvm::dyn_cast<VAArgExpr>(stmt)) {
        inspectType(arg->getWrittenTypeInfo(), arg->getBuiltinLoc(),
                    TypeUse::OptionalSizeofOperand, pending);
      } else if (!ordinaryChildren(*stmt)) {
        // Unhandled forms may carry TypeLocs outside their expression children.
        note(EvaluationUncertainty::UnsupportedExpression, stmt->getBeginLoc());
        continue;
      }
      for (const auto *child : stmt->children())
        pending.push_back(child);
    }
  }

  void appendEvaluatedChildren(const Stmt &stmt, Worklist &pending) {
    if (const auto *decls = llvm::dyn_cast<DeclStmt>(&stmt)) {
      appendDeclarationChildren(*decls, TypeUse::Declaration, pending);
      return;
    }
    if (const auto *trait = llvm::dyn_cast<UnaryExprOrTypeTraitExpr>(&stmt)) {
      if (trait->getKind() == UETT_AlignOf ||
          trait->getKind() == UETT_PreferredAlignOf)
        return;
      if (trait->getKind() != UETT_SizeOf) {
        note(EvaluationUncertainty::UnsupportedExpression,
             trait->getOperatorLoc());
      } else if (trait->isArgumentType()) {
        inspectType(trait->getArgumentTypeInfo(), trait->getOperatorLoc(),
                    TypeUse::Sizeof, pending);
      } else if (trait->getTypeOfArgument()->isVariableArrayType()) {
        pending.push_back(trait->getArgumentExpr());
      } else {
        scanUnevaluatedOperand(*trait->getArgumentExpr());
      }
      return;
    }
    if (const auto *selected = selectedAlternative(stmt)) {
      // Keep the coverage policy for the GNU extension independent of the
      // positive evidence that only its selected expression is evaluated.
      if (llvm::isa<ChooseExpr>(stmt))
        note(EvaluationUncertainty::UnsupportedExpression, stmt.getBeginLoc());
      pending.push_back(selected);
      return;
    }
    if (const auto *label = llvm::dyn_cast<CaseStmt>(&stmt)) {
      // The label is a decision point; the integral constant expression is
      // not evaluated when dispatching the switch.
      pending.push_back(label->getSubStmt());
      return;
    }
    if (const auto *cast = llvm::dyn_cast<ExplicitCastExpr>(&stmt)) {
      if (cast->getTypeAsWritten()->isVariablyModifiedType())
        note(EvaluationUncertainty::VariablyModifiedCast, cast->getExprLoc());
      else
        inspectType(cast->getTypeInfoAsWritten(), cast->getExprLoc(),
                    TypeUse::DetectionOnly, pending);
    } else if (const auto *literal =
                   llvm::dyn_cast<CompoundLiteralExpr>(&stmt)) {
      inspectType(literal->getTypeSourceInfo(), literal->getExprLoc(),
                  TypeUse::DetectionOnly, pending);
    } else if (const auto *offset = llvm::dyn_cast<OffsetOfExpr>(&stmt)) {
      // ADR-019: offsetof has no decision point; a written array index is
      // an evaluated child.
      inspectType(offset->getTypeSourceInfo(), offset->getOperatorLoc(),
                  TypeUse::DetectionOnly, pending);
    } else if (const auto *arg = llvm::dyn_cast<VAArgExpr>(&stmt)) {
      // ADR-019: va_arg has no decision point; the va_list expression is an
      // evaluated child and the written type is inspected like any other.
      inspectType(arg->getWrittenTypeInfo(), arg->getBuiltinLoc(),
                  TypeUse::DetectionOnly, pending);
    } else if (unevaluatedArguments(ctx, stmt)) {
      for (const auto *argument : llvm::cast<CallExpr>(stmt).arguments())
        scanUnevaluatedOperand(*argument);
      return;
    } else if (!ordinaryChildren(stmt)) {
      note(EvaluationUncertainty::UnsupportedExpression, stmt.getBeginLoc());
    }
    for (const auto *child : stmt.children())
      pending.push_back(child);
  }

  const ASTContext &ctx;
  const SourceManager &sm;
  SourceLocation fallback;
  const RegisterPatterns &registers;
  FunctionEvaluation result;
  // ADR-055: the callee names of the direct calls seen so far (a call comes
  // before its children in the walk).
  llvm::DenseSet<const DeclRefExpr *> callees;
  // ADR-055: the initializers of local `static` variables on the tree.
  std::vector<const Expr *> staticInitializers;
};

} // namespace

FunctionEvaluation evaluateFunction(const FunctionDecl &fn,
                                    const RegisterPatterns &registers) {
  return Walker(fn, registers).evaluate(fn);
}

bool matchesPattern(std::string_view pattern, std::string_view name) {
  const auto star = pattern.find('*');
  // Without a `*` the pattern is the whole name.
  if (star == std::string_view::npos)
    return pattern == name;
  const auto first = pattern.substr(0, star);
  if (name.substr(0, first.size()) != first)
    return false;
  auto rest = name.substr(first.size());
  auto parts = pattern.substr(star + 1);
  for (auto next = parts.find('*'); next != std::string_view::npos;
       next = parts.find('*')) {
    const auto part = parts.substr(0, next);
    const auto at = rest.find(part);
    if (at == std::string_view::npos)
      return false;
    rest = rest.substr(at + part.size());
    parts = parts.substr(next + 1);
  }
  return rest.size() >= parts.size() &&
         rest.substr(rest.size() - parts.size()) == parts;
}

std::vector<SymbolReference> initializerReferences(const VarDecl &var) {
  const auto *init = var.getInit();
  // Its accesses are not collected, so no registration applies.
  static const RegisterPatterns none;
  return init ? Walker(var, none).references(*init)
              : std::vector<SymbolReference>{};
}

} // namespace lcm
