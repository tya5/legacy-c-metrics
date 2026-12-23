#include "effective_ast/evidence.h"
#include "effective_ast/evaluation.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/Basic/SourceManager.h"

#include <algorithm>
#include <iterator>

namespace lcm {
namespace {

using namespace clang;

// Compact matched, potentially nested choices before looking up point
// locations.
ConditionalRanges outerRanges(ConditionalRanges ranges) {
  std::sort(ranges.begin(), ranges.end());
  ConditionalRanges outer;
  for (const auto &range : ranges) {
    if (!outer.empty() && range.first <= outer.back().second)
      outer.back().second = std::max(outer.back().second, range.second);
    else
      outer.push_back(range);
  }
  return outer;
}

std::vector<PhysicalEvaluationIssue>
physicalIssues(const SourceManager &sm,
               const std::vector<EvaluationIssue> &issues) {
  std::vector<PhysicalEvaluationIssue> result;
  for (auto issue : issues) {
    PhysicalEvaluationIssue record{issue.reason, std::nullopt};
    if (issue.location.isValid()) {
      const auto [id, offset] = sm.getDecomposedLoc(issue.location);
      if (const auto file = sm.getFileEntryRefForID(id))
        record.location.emplace(file->getName().str(), offset);
    }
    result.push_back(std::move(record));
  }
  return result;
}

class Points {
public:
  Points(const SourceManager &sm, const ConditionalRanges &conditions)
      : sm(sm), conditions(conditions) {}

  // ADR-002: classify the spelling origin of the deciding token.
  PointOrigin origin(SourceLocation loc) const {
    bool bodySpelling = false;
    for (auto spelling = loc; spelling.isMacroID();
         spelling = sm.getImmediateSpellingLoc(spelling))
      bodySpelling |= sm.isMacroBodyExpansion(spelling);
    const auto spelling = sm.getSpellingLoc(loc);
    if (spelling.isValid() && spelling.isFileID()) {
      if (sm.getFileEntryRefForID(sm.getFileID(spelling)))
        return bodySpelling ? PointOrigin::MacroBody : PointOrigin::Source;
      if (sm.isWrittenInBuiltinFile(spelling) ||
          sm.isWrittenInCommandLineFile(spelling) ||
          (loc.isMacroID() && sm.getBufferName(spelling) == "<scratch space>"))
        return PointOrigin::BuiltinOrGenerated;
    }
    return PointOrigin::Unresolved;
  }

  // ADR-002 activation: a point expanded inside a conditional group of the
  // main file belongs to the arm this profile selected.
  bool selectedConditionalArm(SourceLocation expansion) const {
    if (expansion.isInvalid() || !sm.isWrittenInMainFile(expansion))
      return false;
    const unsigned offset = sm.getFileOffset(expansion);
    const auto next = std::upper_bound(
        conditions.begin(), conditions.end(), offset,
        [](unsigned value, const auto &range) { return value < range.first; });
    return next != conditions.begin() && offset < std::prev(next)->second;
  }

private:
  const SourceManager &sm;
  const ConditionalRanges &conditions;
};

} // namespace

AstEvidence collectAstEvidence(ASTContext &ctx, ConditionalRanges conditions) {
  const auto &sm = ctx.getSourceManager();
  conditions = outerRanges(std::move(conditions));
  const Points points(sm, conditions);
  AstEvidence result;
  for (const auto *decl : ctx.getTranslationUnitDecl()->decls()) {
    const auto *fn = llvm::dyn_cast<FunctionDecl>(decl);
    if (!fn || !fn->doesThisDeclarationHaveABody())
      continue;
    const auto at = sm.getExpansionLoc(fn->getLocation());
    if (at.isInvalid() || !sm.isWrittenInMainFile(at))
      continue;
    const auto evaluation = evaluateFunction(*fn);
    OriginCounts counts;
    int64_t conditionalActive = 0;
    for (const auto &point : evaluation.points) {
      const auto origin = points.origin(point.location);
      counts.add(origin);
      const auto expansion = sm.getExpansionLoc(point.location);
      if (origin == PointOrigin::Unresolved)
        result.unresolved.push_back(expansion);
      if (points.selectedConditionalArm(expansion))
        ++conditionalActive;
    }
    result.functions.push_back(
        {fn, summarizeEffective(counts, conditionalActive,
                                physicalIssues(sm, evaluation.issues))});
  }
  return result;
}

} // namespace lcm
