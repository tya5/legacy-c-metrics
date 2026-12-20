#include "preprocessor/replay_evidence.h"

#include "preprocessor/profile_location.h"

#include "clang/Basic/SourceManager.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Preprocessor.h"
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

class ReplayCallbacks final : public PPCallbacks {
public:
  ReplayCallbacks(const SourceManager &sm, ProfileReplayEvidence &evidence)
      : sm(sm), evidence(evidence) {}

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
    if (probe)
      evidence.probeBuiltins.push_back(
          {*probe, locations(sm, name.getLocation())});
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
};

} // namespace

void registerReplayCallbacks(Preprocessor &pp,
                             ProfileReplayEvidence &evidence) {
  pp.addPPCallbacks(
      std::make_unique<ReplayCallbacks>(pp.getSourceManager(), evidence));
}

} // namespace lcm
