#include "effective_ast/evidence.h"
#include "effective_ast/evaluation.h"
#include "preprocessor/profile_location.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/Basic/SourceManager.h"

#include <algorithm>
#include <iterator>

namespace lcm {
namespace {

using namespace clang;
using llvm::json::Array;
using llvm::json::Object;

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

class Points {
public:
  Points(const SourceManager &sm, const ConditionalRanges &conditions,
         Array &diagnostics)
      : sm(sm), conditions(conditions), diagnostics(diagnostics) {}

  Object location(llvm::StringRef kind, SourceLocation loc) {
    const auto expansion = sm.getExpansionLoc(loc);
    bool bodySpelling = false;
    for (auto spelling = loc; spelling.isMacroID();
         spelling = sm.getImmediateSpellingLoc(spelling))
      bodySpelling |= sm.isMacroBodyExpansion(spelling);
    const auto spellingLoc = sm.getSpellingLoc(loc);
    auto spelling = profilePoint(sm, spellingLoc);
    const auto spellingKind = spelling.getString("kind");
    const char *origin = "unresolved";
    if (spellingKind == llvm::StringRef("file"))
      origin = bodySpelling ? "macro_replacement" : "source_file";
    else if (spellingKind == llvm::StringRef("builtin") ||
             spellingKind == llvm::StringRef("command_line") ||
             (loc.isMacroID() && spellingLoc.isValid() &&
              sm.getBufferName(spellingLoc) == "<scratch space>"))
      origin = "builtin_or_generated";

    if (llvm::StringRef(origin) == "unresolved")
      diagnostics.push_back(
          Object{{"code", "unresolved_origin"},
                 {"message",
                  "Clang did not establish the spelling origin of this point"},
                 {"location", profilePoint(sm, expansion)}});

    Array frames;
    // Follow expansion ancestry, not event order. For an argument expansion,
    // its expansion start is the parameter use in the enclosing expansion.
    for (auto frame = loc; frame.isMacroID();) {
      const auto caller = sm.getImmediateExpansionRange(frame).getBegin();
      frames.push_back(Object{
          {"kind", sm.isMacroArgExpansion(frame) ? "argument" : "replacement"},
          {"spelling", profilePoint(sm, sm.getSpellingLoc(frame))},
          {"caller_spelling", profilePoint(sm, sm.getSpellingLoc(caller))},
          {"expansion", profilePoint(sm, sm.getExpansionLoc(caller))}});
      frame = caller;
    }
    return Object{{"kind", kind},
                  {"origin", origin},
                  {"activation", activation(expansion)},
                  {"spelling", std::move(spelling)},
                  {"expansion", profilePoint(sm, expansion)},
                  {"frames", std::move(frames)}};
  }

private:
  const char *activation(SourceLocation loc) const {
    if (loc.isInvalid() || !sm.isWrittenInMainFile(loc))
      return "condition_unknown";
    const unsigned offset = sm.getFileOffset(loc);
    const auto next = std::upper_bound(
        conditions.begin(), conditions.end(), offset,
        [](unsigned value, const auto &range) { return value < range.first; });
    return next != conditions.begin() && offset < std::prev(next)->second
               ? "selected_conditional_arm"
               : "unconditional";
  }

  const SourceManager &sm;
  const ConditionalRanges &conditions;
  Array &diagnostics;
};

} // namespace

Array collectAstEvidence(ASTContext &ctx, ConditionalRanges conditions,
                         Array &diagnostics) {
  const auto &sm = ctx.getSourceManager();
  conditions = outerRanges(std::move(conditions));
  Points evidence(sm, conditions, diagnostics);
  Array functions;
  for (const auto *decl : ctx.getTranslationUnitDecl()->decls()) {
    const auto *fn = llvm::dyn_cast<FunctionDecl>(decl);
    if (!fn || !fn->doesThisDeclarationHaveABody())
      continue;
    const auto at = sm.getExpansionLoc(fn->getLocation());
    if (at.isInvalid() || !sm.isWrittenInMainFile(at))
      continue;
    Array points;
    for (auto point : evaluateFunction(*fn).points)
      points.push_back(evidence.location(point.kind, point.location));
    functions.push_back(Object{{"name", fn->getNameAsString()},
                               {"name_location", profilePoint(sm, at)},
                               {"points", std::move(points)}});
  }
  return functions;
}

} // namespace lcm
