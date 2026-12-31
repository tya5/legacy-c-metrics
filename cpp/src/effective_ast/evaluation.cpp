#include "effective_ast/evaluation.h"
#include "effective_ast/node_rules.h"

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
  return llvm::cast<ChooseExpr>(stmt).getChosenSubExpr();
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
      setParent(*stmt, pending, firstChild);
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
      const auto found = Walker(fn, registers).references(*init);
      auto &[addresses, variables] = result.references;
      addresses.insert(addresses.end(), found.addresses.begin(),
                       found.addresses.end());
      variables.insert(variables.end(), found.variables.begin(),
                       found.variables.end());
    }
    return std::move(result);
  }

  // The expressions and statements `stmt` evaluates.
  void children(const Stmt &stmt, llvm::SmallVectorImpl<const Stmt *> &out) {
    Worklist pending;
    appendEvaluatedChildren(stmt, pending);
    out.append(pending.begin(), pending.end());
  }

  // ADR-055: the references of an expression that is not on a function's
  // evaluated tree (an initializer of static storage).
  SymbolReferences references(const Expr &init) {
    Worklist pending{&init};
    llvm::DenseSet<const Stmt *> visited;
    while (!pending.empty()) {
      const auto *stmt = pending.pop_back_val();
      if (!stmt || !visited.insert(stmt).second)
        continue;
      countAccess(*stmt);
      const auto firstChild = pending.size();
      appendEvaluatedChildren(*stmt, pending);
      setParent(*stmt, pending, firstChild);
      std::reverse(pending.begin() + firstChild, pending.end());
    }
    return std::move(result.references);
  }

private:
  void setParent(const Stmt &stmt, const Worklist &pending,
                 std::size_t firstChild) {
    for (auto i = firstChild; i < pending.size(); ++i)
      if (const auto *child = pending[i])
        parents.try_emplace(child, &stmt);
  }

  // ADR-085: how the code around `reference` uses the variable it names. From
  // the reference outwards, `at` is the variable or a part of it (through
  // parentheses, `.` and a subscript of an array), or its address (through
  // casts and the addition of an integer), which `*`, `->` or a subscript
  // makes the variable again while the pointer is of the address's type.
  VariableUse useOf(const DeclRefExpr &reference) const {
    const Expr *at = &reference;
    // The type of the object whose address `at` is; null for the object.
    QualType object;
    bool sameType = true; // Of every pointer since the address was taken.
    bool moved = false;   // An integer was added since.
    for (;;) {
      const auto *parent = parents.lookup(at);
      const auto *outer = llvm::dyn_cast_or_null<Expr>(parent);
      if (outer && sameValue(*outer)) {
        at = outer;
        continue;
      }
      if (object.isNull()) {
        if (const auto *assembly = llvm::dyn_cast_or_null<AsmStmt>(parent))
          return operandUse(*assembly, *at);
        if (!outer)
          return VariableUse::Read;
        if (const auto *op = llvm::dyn_cast<BinaryOperator>(outer);
            op && op->isAssignmentOp() && op->getLHS() == at)
          return op->isCompoundAssignmentOp() ? VariableUse::ReadWrite
                                              : VariableUse::Write;
        if (const auto *op = llvm::dyn_cast<UnaryOperator>(outer)) {
          if (op->isIncrementDecrementOp())
            return VariableUse::ReadWrite;
          if (op->getOpcode() == UO_AddrOf)
            object = at->getType();
          else if (op->getOpcode() != UO_Real && op->getOpcode() != UO_Imag)
            return VariableUse::Read;
        } else if (const auto *cast = llvm::dyn_cast<CastExpr>(outer)) {
          if (cast->getCastKind() != CK_ArrayToPointerDecay)
            return VariableUse::Read;
          object = cast->getType()->getPointeeType();
        } else if (!llvm::isa<MemberExpr, ArraySubscriptExpr>(outer)) {
          return VariableUse::Read;
        }
        sameType = true;
        moved = false;
        at = outer;
        continue;
      }
      if (const auto *cast = llvm::dyn_cast_or_null<CastExpr>(outer)) {
        if (cast->getCastKind() == CK_ToVoid)
          return VariableUse::Read;
        const auto pointee = cast->getType()->getPointeeType();
        sameType = sameType && !pointee.isNull() &&
                   ctx.hasSameUnqualifiedType(pointee, object);
        at = outer;
        continue;
      }
      if (outer && at->getType()->isPointerType()) {
        if (const auto *op = llvm::dyn_cast<BinaryOperator>(outer);
            op && op->isAdditiveOp() && op->getType()->isPointerType()) {
          moved = true;
          at = outer;
          continue;
        }
        if (sameType && dereferences(*outer, *at)) {
          object = QualType();
          at = outer;
          continue;
        }
      }
      const auto pointee = at->getType()->getPointeeType();
      return !moved && !pointee.isNull() &&
                     ctx.getBaseElementType(pointee).isConstQualified()
                 ? VariableUse::AddressConst
                 : VariableUse::Address;
    }
  }

  // Whether `outer` is the value or the object of its only evaluated operand.
  static bool sameValue(const Expr &outer) {
    if (const auto *op = llvm::dyn_cast<UnaryOperator>(&outer))
      return op->getOpcode() == UO_Extension;
    return llvm::isa<ParenExpr, GenericSelectionExpr, ChooseExpr>(&outer);
  }

  // Whether `outer` is the object the pointer `at` points to, or a part of it.
  static bool dereferences(const Expr &outer, const Expr &at) {
    if (const auto *op = llvm::dyn_cast<UnaryOperator>(&outer))
      return op->getOpcode() == UO_Deref;
    if (const auto *subscript = llvm::dyn_cast<ArraySubscriptExpr>(&outer))
      return subscript->getBase() == &at;
    if (const auto *member = llvm::dyn_cast<MemberExpr>(&outer))
      return member->isArrow();
    return false;
  }

  // ADR-085: an object as an operand of `asm`: an output `=` is written, an
  // output `+` read and written, an input read.
  static VariableUse operandUse(const AsmStmt &assembly, const Expr &operand) {
    for (unsigned i = 0; i < assembly.getNumOutputs(); ++i)
      if (assembly.getOutputExpr(i) == &operand)
        return assembly.isOutputPlusConstraint(i) ? VariableUse::ReadWrite
                                                  : VariableUse::Write;
    return VariableUse::Read;
  }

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
          result.references.variables.push_back(
              {var, useOf(*ref), ref->getLocation()});
        }
      } else if (const auto *fn =
                     llvm::dyn_cast<FunctionDecl>(ref->getDecl())) {
        // ADR-055: a function named other than as a direct call's callee.
        if (!callees.contains(ref) && !fn->getName().starts_with("__builtin_"))
          result.references.addresses.push_back(fn);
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
                   Worklist &pending, bool behindPointer = false) {
    if (!info) {
      note(EvaluationUncertainty::UnsupportedType, at);
      return;
    }
    // Inspect only the written declarator spine, not a canonical type or any
    // type reached through an alias or a nested prototype's parameters.
    for (auto loc = info->getTypeLoc(); loc; loc = loc.getNextTypeLoc()) {
      switch (typeRule(loc.getTypeLocClass())) {
      case TypeRule::Inside:
        break;
      case TypeRule::Pointer:
        behindPointer = true;
        break;
      case TypeRule::Alias:
        return;
      case TypeRule::VariableArray: {
        const auto array = loc.castAs<VariableArrayTypeLoc>();
        const auto *size = array.getSizeExpr();
        const auto bracket = array.getLBracketLoc();
        if (!size || bracket.isInvalid()) {
          note(EvaluationUncertainty::UnsupportedType, at);
          break;
        }
        // A fixed dimension around a VLA may itself have VariableArrayType.
        if (size->isIntegerConstantExpr(ctx))
          break;
        if ((use == TypeUse::Sizeof && behindPointer) ||
            use == TypeUse::OptionalSizeofOperand)
          note(EvaluationUncertainty::OptionalSizeofBound, bracket);
        else if (use == TypeUse::Sizeof || use == TypeUse::Declaration)
          pending.push_back(size);
        else
          note(EvaluationUncertainty::UnsupportedType, bracket);
        break;
      }
      case TypeRule::TypeofExpression: {
        // ADR-090: the operand is evaluated when its type is variably
        // modified; within an unevaluated operand it is only scanned.
        const auto *operand =
            loc.castAs<TypeOfExprTypeLoc>().getUnderlyingExpr();
        if (use == TypeUse::OptionalSizeofOperand ||
            operand->getType()->isVariablyModifiedType())
          pending.push_back(operand);
        else
          scanUnevaluatedOperand(*operand);
        return;
      }
      case TypeRule::TypeofType:
        inspectType(loc.castAs<TypeOfTypeLoc>().getUnmodifiedTInfo(), at, use,
                    pending, behindPointer);
        return;
      case TypeRule::Undecided:
      case TypeRule::Unclassified:
        note(EvaluationUncertainty::UnsupportedType,
             loc.getBeginLoc().isValid() ? loc.getBeginLoc() : at);
        return;
      }
    }
  }

  void appendDeclarationChildren(const DeclStmt &stmt, TypeUse use,
                                 Worklist &pending) {
    for (const auto *decl : stmt.decls()) {
      switch (declRule(decl->getKind())) {
      case DeclRule::Variable: {
        const auto *var = llvm::cast<VarDecl>(decl);
        inspectType(var->getTypeSourceInfo(), var->getLocation(), use, pending);
        // A static-storage initializer does not run on function entry.
        if (const auto *init = var->getInit(); init && var->hasLocalStorage())
          pending.push_back(init);
        else if (init && use == TypeUse::Declaration)
          staticInitializers.push_back(init);
        break;
      }
      case DeclRule::Typedef: {
        const auto *alias = llvm::cast<TypedefDecl>(decl);
        inspectType(alias->getTypeSourceInfo(), alias->getLocation(), use,
                    pending);
        break;
      }
      case DeclRule::Record:
        appendRecordChildren(*llvm::cast<RecordDecl>(decl), use, pending);
        break;
      case DeclRule::Nothing:
        break;
      case DeclRule::Field:
      case DeclRule::Undecided:
      case DeclRule::Unclassified:
        note(EvaluationUncertainty::UnsupportedDeclaration,
             decl->getLocation());
        break;
      }
    }
  }

  // ADR-019: a block-scope struct or union declaration has no decision point.
  // Its member types are inspected like any declared type, so a (GNU)
  // variably modified member still has its bound evaluated and counted.
  void appendRecordChildren(const RecordDecl &record, TypeUse use,
                            Worklist &pending) {
    for (const auto *member : record.decls()) {
      switch (declRule(member->getKind())) {
      case DeclRule::Field: {
        const auto *field = llvm::cast<FieldDecl>(member);
        inspectType(field->getTypeSourceInfo(), field->getLocation(), use,
                    pending);
        break;
      }
      case DeclRule::Record:
        appendRecordChildren(*llvm::cast<RecordDecl>(member), use, pending);
        break;
      case DeclRule::Nothing:
        break;
      case DeclRule::Variable:
      case DeclRule::Typedef:
      case DeclRule::Undecided:
      case DeclRule::Unclassified:
        note(EvaluationUncertainty::UnsupportedDeclaration,
             member->getLocation());
        break;
      }
    }
  }

  // The written type of an expression of `StmtRule::Typed`.
  void inspectWrittenType(const Stmt &stmt, TypeUse use, Worklist &pending) {
    if (const auto *cast = llvm::dyn_cast<ExplicitCastExpr>(&stmt))
      inspectType(cast->getTypeInfoAsWritten(), cast->getExprLoc(), use,
                  pending);
    else if (const auto *literal = llvm::dyn_cast<CompoundLiteralExpr>(&stmt))
      inspectType(literal->getTypeSourceInfo(), literal->getExprLoc(), use,
                  pending);
    // ADR-019: offsetof and va_arg have no decision point; a written array
    // index, or the va_list expression, is an evaluated child.
    else if (const auto *offset = llvm::dyn_cast<OffsetOfExpr>(&stmt))
      inspectType(offset->getTypeSourceInfo(), offset->getOperatorLoc(), use,
                  pending);
    else {
      const auto &arg = llvm::cast<VAArgExpr>(stmt);
      inspectType(arg.getWrittenTypeInfo(), arg.getBuiltinLoc(), use, pending);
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
      switch (stmtRule(stmt->getStmtClass())) {
      case StmtRule::Trait: {
        const auto &trait = llvm::cast<UnaryExprOrTypeTraitExpr>(*stmt);
        if (trait.getKind() == UETT_SizeOf) {
          if (trait.isArgumentType())
            inspectType(trait.getArgumentTypeInfo(), trait.getOperatorLoc(),
                        TypeUse::OptionalSizeofOperand, pending);
          else
            pending.push_back(trait.getArgumentExpr());
        }
        continue;
      }
      case StmtRule::Skip:
        continue;
      case StmtRule::Select:
        pending.push_back(selectedAlternative(*stmt));
        continue;
      case StmtRule::Case:
        pending.push_back(llvm::cast<CaseStmt>(stmt)->getSubStmt());
        continue;
      case StmtRule::Declarations:
        appendDeclarationChildren(*llvm::cast<DeclStmt>(stmt),
                                  TypeUse::OptionalSizeofOperand, pending);
        continue;
      case StmtRule::Typed:
        inspectWrittenType(*stmt, TypeUse::OptionalSizeofOperand, pending);
        break;
      case StmtRule::Walk:
      case StmtRule::Call:
        break;
      case StmtRule::Undecided:
      case StmtRule::Unclassified:
        // Undecided forms may carry TypeLocs outside their children.
        note(EvaluationUncertainty::UnsupportedExpression, stmt->getBeginLoc());
        continue;
      }
      for (const auto *child : stmt->children())
        pending.push_back(child);
    }
  }

  // `sizeof` and the like: only `sizeof` of a variably modified operand
  // evaluates it.
  void appendTraitChildren(const UnaryExprOrTypeTraitExpr &trait,
                           Worklist &pending) {
    switch (traitRule(trait.getKind())) {
    case TraitRule::Nothing:
      return;
    case TraitRule::SizeOf:
      break;
    case TraitRule::Undecided:
    case TraitRule::Unclassified:
      note(EvaluationUncertainty::UnsupportedExpression,
           trait.getOperatorLoc());
      return;
    }
    if (trait.isArgumentType())
      inspectType(trait.getArgumentTypeInfo(), trait.getOperatorLoc(),
                  TypeUse::Sizeof, pending);
    else if (trait.getTypeOfArgument()->isVariableArrayType())
      pending.push_back(trait.getArgumentExpr());
    else
      scanUnevaluatedOperand(*trait.getArgumentExpr());
  }

  void appendEvaluatedChildren(const Stmt &stmt, Worklist &pending) {
    switch (stmtRule(stmt.getStmtClass())) {
    case StmtRule::Declarations:
      appendDeclarationChildren(llvm::cast<DeclStmt>(stmt),
                                TypeUse::Declaration, pending);
      return;
    case StmtRule::Trait:
      appendTraitChildren(llvm::cast<UnaryExprOrTypeTraitExpr>(stmt), pending);
      return;
    case StmtRule::Select:
      pending.push_back(selectedAlternative(stmt));
      return;
    case StmtRule::Case:
      // The label is a decision point; the integral constant expression is
      // not evaluated when dispatching the switch.
      pending.push_back(llvm::cast<CaseStmt>(stmt).getSubStmt());
      return;
    case StmtRule::Skip:
      return;
    case StmtRule::Typed:
      if (const auto *cast = llvm::dyn_cast<ExplicitCastExpr>(&stmt);
          cast && cast->getTypeAsWritten()->isVariablyModifiedType())
        note(EvaluationUncertainty::VariablyModifiedCast, cast->getExprLoc());
      else
        inspectWrittenType(stmt, TypeUse::DetectionOnly, pending);
      break;
    case StmtRule::Call:
      if (unevaluatedArguments(ctx, stmt)) {
        for (const auto *argument : llvm::cast<CallExpr>(stmt).arguments())
          scanUnevaluatedOperand(*argument);
        return;
      }
      break;
    case StmtRule::Walk:
      break;
    case StmtRule::Undecided:
    case StmtRule::Unclassified:
      note(EvaluationUncertainty::UnsupportedExpression, stmt.getBeginLoc());
      break;
    }
    for (const auto *child : stmt.children())
      pending.push_back(child);
  }

  const ASTContext &ctx;
  const SourceManager &sm;
  SourceLocation fallback;
  const RegisterPatterns &registers;
  FunctionEvaluation result;
  // The statement whose evaluated child each visited one is.
  llvm::DenseMap<const Stmt *, const Stmt *> parents;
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

void evaluatedChildren(const FunctionDecl &fn, const Stmt &stmt,
                       llvm::SmallVectorImpl<const Stmt *> &out) {
  static const RegisterPatterns none;
  Walker(fn, none).children(stmt, out);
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

SymbolReferences initializerReferences(const VarDecl &var) {
  const auto *init = var.getInit();
  // Its accesses are not collected, so no registration applies.
  static const RegisterPatterns none;
  return init ? Walker(var, none).references(*init)
              : SymbolReferences{};
}

} // namespace lcm
