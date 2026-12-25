#include "function_correspondence/profile_evidence.h"

#include "source_index/physical_token.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/AST/Stmt.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Lex/Lexer.h"

namespace lcm {
namespace {

using namespace clang;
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

// ADR-019: the name token and both body braces must be written in the main
// file; the return type and parameters may contain macro expansions.
std::optional<WrittenAnchors> anchors(const FunctionDecl &fn,
                                      const SourceManager &sm,
                                      const LangOptions &lang,
                                      llvm::StringRef bytes) {
  const auto *body = llvm::dyn_cast_or_null<CompoundStmt>(fn.getBody());
  if (!body)
    return std::nullopt;
  const auto name = mainToken(sm, lang, bytes, fn.getLocation());
  const auto open = mainToken(sm, lang, bytes, body->getLBracLoc());
  const auto close = mainToken(sm, lang, bytes, body->getRBracLoc());
  if (!name || !open || !close || name->kind != tok::raw_identifier ||
      open->kind != tok::l_brace || close->kind != tok::r_brace ||
      name->start >= open->start || open->start >= close->start)
    return std::nullopt;
  return WrittenAnchors{name->start, open->start, close->start};
}

} // namespace

ProfileCorrespondence matchDefinitions(ASTContext &ctx,
                                       const IndexedMain &source,
                                       DefinitionObserver observe) {
  ProfileCorrespondence result;
  const auto &sm = ctx.getSourceManager();
  const auto bytes = sm.getBufferDataOrNone(sm.getMainFileID());
  if (!bytes)
    return result;
  result.astObserved = true;
  for (const auto *decl : ctx.getTranslationUnitDecl()->decls()) {
    const auto *fn = llvm::dyn_cast<FunctionDecl>(decl);
    if (!fn || !fn->doesThisDeclarationHaveABody())
      continue;
    // Keep main-related generated definitions for the internal evidence, but
    // pass no direct anchors when a definition relies on projected positions.
    const auto at = sm.getExpansionLoc(fn->getLocation());
    if (at.isInvalid() || sm.getFileID(at) != sm.getMainFileID())
      continue;
    if (observe)
      observe(*fn, result.definitions.size());
    result.definitions.push_back(
        {fn->getNameAsString(), anchors(*fn, sm, ctx.getLangOpts(), *bytes)});
  }

  std::vector<EffectiveDefinitionCandidate> candidates;
  candidates.reserve(result.definitions.size());
  for (const auto &fn : result.definitions)
    candidates.push_back({fn.name, fn.directAnchors});
  result.pairs = matchFunctions(source, {*bytes, candidates});
  return result;
}

} // namespace lcm
