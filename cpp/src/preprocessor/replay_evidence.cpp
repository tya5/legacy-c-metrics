#include "preprocessor/replay_evidence.h"

#include "preprocessor/profile_location.h"
#include "preprocessor/restricted_profile.h"

#include "clang/AST/RecursiveASTVisitor.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Preprocessor.h"
#include "llvm/ADT/SmallPtrSet.h"
#include "llvm/ADT/StringSwitch.h"

namespace lcm {
namespace {

using namespace clang;

bool separator(char c) { return c == '/' || c == '\\'; }

ReplayLookupPath lookupPath(llvm::StringRef name) {
  const bool rooted = !name.empty() && separator(name[0]);
  const bool drive = name.size() >= 2 && name[1] == ':' &&
                     (('A' <= name[0] && name[0] <= 'Z') ||
                      ('a' <= name[0] && name[0] <= 'z'));
  bool parent = false;
  for (llvm::StringRef rest = drive ? name.drop_front(2) : name;;) {
    const auto slash = rest.find_first_of("/\\");
    if (rest.substr(0, slash) == "..") {
      parent = true;
      break;
    }
    if (slash == llvm::StringRef::npos)
      break;
    rest = rest.drop_front(slash + 1);
  }
  return {rooted, drive, rooted && name.size() >= 2 && separator(name[1]),
          name.contains('\\'), parent};
}

std::optional<ReplayPhysicalPoint> physical(const SourceManager &sm,
                                            SourceLocation loc) {
  if (loc.isInvalid() || !loc.isFileID())
    return std::nullopt;
  const auto [id, offset] = sm.getDecomposedLoc(loc);
  if (const auto file = sm.getFileEntryRefForID(id))
    return ReplayPhysicalPoint{portableProfilePath(file->getName()), offset};
  return std::nullopt;
}

ReplayLocations locations(const SourceManager &sm, SourceLocation loc) {
  return {physical(sm, sm.getSpellingLoc(loc)),
          physical(sm, sm.getExpansionLoc(loc))};
}

using SourceBuiltin = ReplaySourceLocationBuiltin;

class SourceLocationVisitor
    : public RecursiveASTVisitor<SourceLocationVisitor> {
public:
  SourceLocationVisitor(const SourceManager &sm,
                        ReplaySourceLocationEvidence &out)
      : sm(sm), out(out) {}

  bool VisitSourceLocExpr(const SourceLocExpr *expr) {
    std::optional<SourceBuiltin> kind;
    switch (expr->getIdentKind()) {
    case SourceLocIdentKind::File:
      kind = SourceBuiltin::File;
      break;
    case SourceLocIdentKind::FileName:
      kind = SourceBuiltin::FileName;
      break;
    default:
      break;
    }
    if (kind && visited.insert(expr).second)
      out.astExpressions.push_back({*kind, locations(sm, expr->getLocation())});
    return true;
  }

private:
  const SourceManager &sm;
  ReplaySourceLocationEvidence &out;
  llvm::SmallPtrSet<const SourceLocExpr *, 16> visited;
};

class ReplayCallbacks final : public PPCallbacks {
public:
  ReplayCallbacks(const SourceManager &sm, ProfileReplayEvidence &evidence,
                  RestrictedIncludeEvidence *restricted)
      : sm(sm), evidence(evidence), restricted(restricted) {}

  void InclusionDirective(SourceLocation hash, const Token &directive,
                          llvm::StringRef name, bool angled,
                          CharSourceRange filename, OptionalFileEntryRef file,
                          llvm::StringRef, llvm::StringRef, const Module *,
                          SrcMgr::CharacteristicKind) override {
    auto form = ReplayLookupForm::Unknown;
    if (const auto *id = directive.getIdentifierInfo()) {
      switch (id->getPPKeywordID()) {
      case tok::pp_include:
        form = ReplayLookupForm::Include;
        break;
      case tok::pp_include_next:
        form = ReplayLookupForm::IncludeNext;
        if (restricted)
          ++restricted->includeNextNotifications;
        break;
      case tok::pp_import:
        // Keep the preexisting lookup form (Unknown) and ordinary replay
        // qualification unchanged. This is not a module import event.
        if (restricted)
          ++restricted->importNotifications;
        break;
      default:
        break;
      }
    }
    lookup(ReplayLookupKind::Include, form, name, angled, hash,
           filename.getBegin(), file);
  }

  void HasInclude(SourceLocation operand, llvm::StringRef name, bool angled,
                  OptionalFileEntryRef file,
                  SrcMgr::CharacteristicKind) override {
    lookup(ReplayLookupKind::HasInclude, ReplayLookupForm::Unknown, name,
           angled, {}, operand, file);
  }

  void PragmaDirective(SourceLocation loc,
                       PragmaIntroducerKind introducer) override {
    // LLVM 18.1.8 calls this before checking PragmasEnabled and before
    // namespace/handler dispatch. Do not interpret it as a handler event.
    const auto record = [&](ReplayPragmaIntroducer kind) {
      evidence.pragmaStarts.push_back({kind, locations(sm, loc)});
    };
    switch (introducer) {
    case PIK_HashPragma:
      record(ReplayPragmaIntroducer::HashPragma);
      break;
    case PIK__Pragma:
      record(ReplayPragmaIntroducer::CPragmaOperator);
      break;
    case PIK___pragma:
      record(ReplayPragmaIntroducer::MsPragmaOperator);
      break;
    }
  }

  void MacroExpands(const Token &name, const MacroDefinition &definition,
                    clang::SourceRange, const MacroArgs *) override {
    if (!definition.getMacroInfo()->isBuiltinMacro())
      return;
    const auto identifier = name.getIdentifierInfo()->getName();
    using Probe = ReplayProbeBuiltin;
    const auto probe = llvm::StringSwitch<std::optional<Probe>>(identifier)
                           .Case("__has_include", Probe::HasInclude)
                           .Case("__has_include_next", Probe::HasIncludeNext)
                           .Default(std::nullopt);
    if (probe) {
      if (restricted && *probe == Probe::HasIncludeNext)
        ++restricted->hasIncludeNextExpansions;
      evidence.probeBuiltins.push_back(
          {*probe, locations(sm, name.getLocation())});
    }
    using Time = ReplayTimeBuiltin;
    const auto time = llvm::StringSwitch<std::optional<Time>>(identifier)
                          .Case("__DATE__", Time::Date)
                          .Case("__TIME__", Time::Time)
                          .Case("__TIMESTAMP__", Time::Timestamp)
                          .Default(std::nullopt);
    if (time)
      evidence.timeBuiltins.push_back(
          {*time, locations(sm, name.getLocation())});
    using File = ReplayFileBuiltin;
    const auto file = llvm::StringSwitch<std::optional<File>>(identifier)
                          .Case("__FILE__", File::File)
                          .Case("__FILE_NAME__", File::FileName)
                          .Case("__BASE_FILE__", File::BaseFile)
                          .Default(std::nullopt);
    if (file)
      evidence.fileBuiltins.push_back(
          {*file, locations(sm, name.getLocation())});
  }

private:
  void lookup(ReplayLookupKind kind, ReplayLookupForm form,
              llvm::StringRef name, bool angled, SourceLocation hash,
              SourceLocation operand, OptionalFileEntryRef file) {
    evidence.lookups.push_back(
        {kind, form, name.str(), angled, physical(sm, hash),
         locations(sm, operand),
         file ? std::optional{portableProfilePath(file->getName())}
              : std::nullopt,
         lookupPath(name)});
  }

  const SourceManager &sm;
  ProfileReplayEvidence &evidence;
  RestrictedIncludeEvidence *restricted;
};

} // namespace

void registerReplayCallbacks(Preprocessor &pp, ProfileReplayEvidence &evidence,
                             RestrictedIncludeEvidence *restricted) {
  const auto &sm = pp.getSourceManager();
  pp.addPPCallbacks(
      std::make_unique<ReplayCallbacks>(sm, evidence, restricted));
  auto &out = evidence.sourceLocation;
  // Observe Clang's final token stream; do not enable additional lex modes
  // or inspect raw spelling to guess whether a token reached Sema.
  pp.setTokenWatcher([&sm, &out](const Token &token) {
    if (token.is(tok::kw___builtin_FILE))
      out.tokenCandidates.push_back(
          {SourceBuiltin::File, locations(sm, token.getLocation())});
    else if (token.is(tok::kw___builtin_FILE_NAME))
      out.tokenCandidates.push_back(
          {SourceBuiltin::FileName, locations(sm, token.getLocation())});
  });
  out.tokenWatcherInstalled = true;
}

void collectReplaySourceLocationExpressions(
    ASTContext &context, ReplaySourceLocationEvidence &evidence) {
  SourceLocationVisitor visitor(context.getSourceManager(), evidence);
  evidence.astWalk = visitor.TraverseDecl(context.getTranslationUnitDecl())
                         ? ReplaySourceLocationWalk::VisitedRetainedAst
                         : ReplaySourceLocationWalk::Interrupted;
}

} // namespace lcm
