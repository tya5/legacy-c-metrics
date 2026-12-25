#include "function_correspondence/profile_evidence.h"

#include "source_index/physical_token.h"

#include "clang/AST/ASTContext.h"
#include "clang/AST/Decl.h"
#include "clang/AST/Stmt.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Lex/Lexer.h"
#include "llvm/ADT/STLExtras.h"

namespace lcm {
namespace {

using namespace clang;
struct PhysicalToken {
  tok::TokenKind kind;
  std::size_t start;
  std::size_t end; // exclusive
};

bool among(llvm::ArrayRef<FileID> inclusions, FileID id) {
  return llvm::is_contained(inclusions, id);
}

std::optional<PhysicalToken> fileToken(const SourceManager &sm,
                                       const LangOptions &lang,
                                       llvm::StringRef bytes,
                                       llvm::ArrayRef<FileID> inclusions,
                                       SourceLocation original) {
  if (!original.isFileID() || original.isInvalid() ||
      !among(inclusions, sm.getFileID(original)))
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

// ADR-022: both body braces must be written in the file; the declarator,
// the name included, may come from macro expansions.
std::optional<BodyBraces> braces(const FunctionDecl &fn,
                                 const SourceManager &sm,
                                 const LangOptions &lang,
                                 llvm::StringRef bytes,
                                 llvm::ArrayRef<FileID> inclusions) {
  const auto *body = llvm::dyn_cast_or_null<CompoundStmt>(fn.getBody());
  if (!body)
    return std::nullopt;
  const auto open =
      fileToken(sm, lang, bytes, inclusions, body->getLBracLoc());
  const auto close =
      fileToken(sm, lang, bytes, inclusions, body->getRBracLoc());
  if (!open || !close || open->kind != tok::l_brace ||
      close->kind != tok::r_brace || open->start >= close->start)
    return std::nullopt;
  return BodyBraces{open->start, close->start};
}

} // namespace

ProfileCorrespondence matchDefinitions(ASTContext &ctx,
                                       const IndexedMain &source,
                                       llvm::ArrayRef<FileID> inclusions,
                                       DefinitionObserver observe) {
  ProfileCorrespondence result;
  const auto &sm = ctx.getSourceManager();
  if (inclusions.empty())
    return result;
  const auto bytes = sm.getBufferDataOrNone(inclusions.front());
  if (!bytes)
    return result;
  result.astObserved = true;
  for (const auto *decl : ctx.getTranslationUnitDecl()->decls()) {
    const auto *fn = llvm::dyn_cast<FunctionDecl>(decl);
    if (!fn || !fn->doesThisDeclarationHaveABody())
      continue;
    // Keep the file's generated definitions for the internal evidence, but
    // pass no braces when a definition relies on projected positions.
    const auto at = sm.getExpansionLoc(fn->getLocation());
    if (at.isInvalid() || !among(inclusions, sm.getFileID(at)))
      continue;
    if (observe)
      observe(*fn, result.definitions.size());
    result.definitions.push_back(
        {braces(*fn, sm, ctx.getLangOpts(), *bytes, inclusions)});
  }

  std::vector<EffectiveDefinitionCandidate> candidates;
  candidates.reserve(result.definitions.size());
  for (const auto &fn : result.definitions)
    candidates.push_back({fn.braces});
  result.pairs = matchFunctions(source, {*bytes, candidates});
  return result;
}

} // namespace lcm
