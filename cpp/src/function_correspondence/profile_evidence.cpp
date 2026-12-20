#include "function_correspondence/profile_evidence.h"

#include "source_index/physical_token.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/AST/Stmt.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Lex/Lexer.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Preprocessor.h"

#include <algorithm>
#include <cassert>
#include <limits>
#include <memory>

namespace lcm {
namespace {

using namespace clang;
using Interval = std::pair<std::size_t, std::size_t>;

struct PhysicalToken {
  tok::TokenKind kind;
  std::size_t start;
  std::size_t end; // exclusive
};

std::optional<PhysicalToken> mainToken(const SourceManager &sm,
                                       const LangOptions &lang,
                                       llvm::StringRef bytes,
                                       SourceLocation original) {
  if (!original.isFileID() || original.isInvalid() ||
      sm.getFileID(original) != sm.getMainFileID())
    return std::nullopt;
  const std::size_t start = sm.getFileOffset(original);
  if (start >= bytes.size())
    return std::nullopt;
  Token token;
  if (Lexer::getRawToken(original, token, sm, lang) ||
      token.getLocation() != original || token.getLength() == 0 ||
      token.getLength() > bytes.size() - start || token.is(tok::eof))
    return std::nullopt;
  const std::size_t end = start + token.getLength();
  const auto prefix =
      token.needsCleaning() ? leadingSpliceBytes(bytes.slice(start, end)) : 0;
  return PhysicalToken{token.getKind(), start + prefix, end};
}

// Use projection only to conservatively bound where an uncertain expansion
// could interfere. These locations may never become definition anchors.
std::optional<Interval> mainExtent(const SourceManager &sm,
                                   const LangOptions &lang,
                                   llvm::StringRef bytes, SourceLocation loc) {
  if (loc.isInvalid())
    return std::nullopt;
  const auto expansion = sm.getExpansionRange(loc);
  auto bound = [&](SourceLocation pos, bool end) -> std::optional<std::size_t> {
    if (pos.isInvalid() || !pos.isFileID())
      return std::nullopt;
    bool throughInclude = false;
    while (sm.getFileID(pos) != sm.getMainFileID()) {
      pos = sm.getIncludeLoc(sm.getFileID(pos));
      if (pos.isInvalid() || !pos.isFileID())
        return std::nullopt;
      throughInclude = true;
    }
    const auto offset = sm.getFileOffset(pos);
    if (end && !throughInclude && expansion.isCharRange())
      return offset <= bytes.size() ? std::optional<std::size_t>(offset)
                                    : std::nullopt;
    if (const auto token = mainToken(sm, lang, bytes, pos))
      return end ? token->end : token->start;
    return std::nullopt;
  };
  const auto first = bound(expansion.getBegin(), false);
  const auto last = bound(expansion.getEnd(), true);
  if (!first || !last || *first >= *last)
    return std::nullopt;
  return Interval{*first, *last};
}

std::optional<DefinitionAnchors> anchors(const FunctionDecl &fn,
                                         const SourceManager &sm,
                                         const LangOptions &lang,
                                         llvm::StringRef bytes) {
  const auto *body = llvm::dyn_cast_or_null<CompoundStmt>(fn.getBody());
  if (!body)
    return std::nullopt;
  const auto start = mainToken(sm, lang, bytes, fn.getBeginLoc());
  const auto name = mainToken(sm, lang, bytes, fn.getLocation());
  const auto open = mainToken(sm, lang, bytes, body->getLBracLoc());
  const auto close = mainToken(sm, lang, bytes, body->getRBracLoc());
  if (!start || !name || !open || !close || name->kind != tok::raw_identifier ||
      open->kind != tok::l_brace || close->kind != tok::r_brace ||
      start->start > name->start || name->start >= open->start ||
      open->start >= close->start)
    return std::nullopt;
  return DefinitionAnchors{start->start, name->start, open->start,
                           close->start};
}

void coalesce(std::vector<Interval> &intervals) {
  std::sort(intervals.begin(), intervals.end());
  std::size_t size = 0;
  for (auto interval : intervals) {
    if (size && interval.first <= intervals[size - 1].second)
      intervals[size - 1].second =
          std::max(intervals[size - 1].second, interval.second);
    else
      intervals[size++] = interval;
  }
  intervals.resize(size);
}

bool overlaps(llvm::ArrayRef<Interval> sorted, std::size_t start,
              std::size_t end) {
  const auto first =
      std::upper_bound(sorted.begin(), sorted.end(), start,
                       [](std::size_t offset, const Interval &interval) {
                         return offset < interval.second;
                       });
  return first != sorted.end() && first->first < end;
}

} // namespace

class DefinitionCallbacks final : public PPCallbacks {
public:
  DefinitionCallbacks(const Preprocessor &pp, DefinitionMacroEvidence &evidence)
      : pp(pp), evidence(evidence) {}

  void MacroExpands(const Token &name, const MacroDefinition &,
                    clang::SourceRange range, const MacroArgs *) override {
    evidence.observe(pp, name.getLocation(), range);
  }

  void EndOfMainFile() override { evidence.complete = true; }

private:
  const Preprocessor &pp;
  DefinitionMacroEvidence &evidence;
};

void DefinitionMacroEvidence::registerWith(Preprocessor &pp) {
  assert(!manager && "one PP session per definition observer");
  manager = &pp.getSourceManager();
  pp.addPPCallbacks(std::make_unique<DefinitionCallbacks>(pp, *this));
}

void DefinitionMacroEvidence::observe(const Preprocessor &pp,
                                      SourceLocation name,
                                      clang::SourceRange invocation) {
  const auto &sm = pp.getSourceManager();
  const auto bytes = sm.getBufferDataOrNone(sm.getMainFileID());
  if (!bytes) {
    uncertain.emplace_back(0, std::numeric_limits<std::size_t>::max());
    return;
  }
  const auto &lang = pp.getLangOpts();
  const auto start = mainToken(sm, lang, *bytes, invocation.getBegin());
  const auto end = mainToken(sm, lang, *bytes, invocation.getEnd());
  if (name == invocation.getBegin() && start && end &&
      start->start <= end->start) {
    exact.emplace_back(start->start, end->end);
    return;
  }

  // Mixed or macro-derived endpoints cannot prove a contiguous written
  // invocation. Take a conservative hull of the outer expansion extents;
  // if any endpoint has no defensible main extent, do not certify any header.
  const auto a = mainExtent(sm, lang, *bytes, name);
  const auto b = mainExtent(sm, lang, *bytes, invocation.getBegin());
  const auto c = mainExtent(sm, lang, *bytes, invocation.getEnd());
  if (!a || !b || !c) {
    uncertain.emplace_back(0, bytes->size());
    return;
  }
  uncertain.emplace_back(std::min({a->first, b->first, c->first}),
                         std::max({a->second, b->second, c->second}));
}

ProfileCorrespondence
DefinitionMacroEvidence::match(ASTContext &ctx, const IndexedMain &source,
                               DefinitionObserver observe) {
  ProfileCorrespondence result;
  const auto &sm = ctx.getSourceManager();
  if (manager != &sm || !complete)
    return result;
  const auto bytes = sm.getBufferDataOrNone(sm.getMainFileID());
  if (!bytes)
    return result;
  result.astObserved = true;
  coalesce(exact);
  coalesce(uncertain);
  for (const auto *decl : ctx.getTranslationUnitDecl()->decls()) {
    const auto *fn = llvm::dyn_cast<FunctionDecl>(decl);
    if (!fn || !fn->doesThisDeclarationHaveABody())
      continue;
    // Keep main-related generated definitions for the internal evidence, but
    // pass no direct anchors when a definition relies on projected positions.
    const auto at = sm.getExpansionLoc(fn->getLocation());
    if (at.isInvalid() || sm.getFileID(at) != sm.getMainFileID())
      continue;
    const auto proof = anchors(*fn, sm, ctx.getLangOpts(), *bytes);
    auto macros = HeaderMacroEvidence::Unproven;
    if (proof && !overlaps(uncertain, proof->declaration, proof->bodyOpen))
      macros = overlaps(exact, proof->declaration, proof->bodyOpen)
                   ? HeaderMacroEvidence::Expansion
                   : HeaderMacroEvidence::NoExpansion;
    if (observe)
      observe(*fn, result.definitions.size());
    result.definitions.push_back({fn->getNameAsString(), proof, macros});
  }

  std::vector<EffectiveDefinitionCandidate> candidates;
  candidates.reserve(result.definitions.size());
  for (const auto &fn : result.definitions)
    candidates.push_back({fn.name, fn.directAnchors, fn.headerMacros});
  result.pairs = matchFunctions(source, {*bytes, candidates});
  return result;
}

} // namespace lcm
