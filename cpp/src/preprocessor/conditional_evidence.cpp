#include "preprocessor/conditional_evidence.h"

#include <cstdint> // Required before LLVM 18.1.8 SmallVector.h with GCC 15.

#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Lex/PPCallbacks.h"
#include "clang/Lex/Preprocessor.h"
#include "clang/Lex/PreprocessorOptions.h"
#include "llvm/Support/ErrorHandling.h"

#include <map>
#include <memory>

namespace lcm {
namespace {

using namespace clang;
using Arm = ConditionalArmKind;
using Evaluation = ConditionalEvaluation;
using Selection = ConditionalSelection;

Evaluation evaluation(PPCallbacks::ConditionValueKind value) {
  switch (value) {
  case PPCallbacks::CVK_True:
    return Evaluation::True;
  case PPCallbacks::CVK_False:
    return Evaluation::False;
  case PPCallbacks::CVK_NotEvaluated:
    return Evaluation::NotEvaluated;
  }
  llvm_unreachable("unknown Clang conditional evaluation");
}

class ConditionalCallbacks final : public PPCallbacks {
public:
  ConditionalCallbacks(Preprocessor &pp, ProfileConditionalEvidence &evidence)
      : pp(pp), sm(pp.getSourceManager()), evidence(evidence) {}

  void If(SourceLocation loc, SourceRange, ConditionValueKind value) override {
    opening(Arm::If, loc, evaluation(value));
  }
  void Ifdef(SourceLocation loc, const Token &,
             const MacroDefinition &definition) override {
    opening(Arm::Ifdef, loc, definition ? Evaluation::True : Evaluation::False);
  }
  void Ifndef(SourceLocation loc, const Token &,
              const MacroDefinition &definition) override {
    opening(Arm::Ifndef, loc,
            definition ? Evaluation::False : Evaluation::True);
  }
  void Elif(SourceLocation loc, SourceRange, ConditionValueKind value,
            SourceLocation ifLoc) override {
    sibling(Arm::Elif, loc, ifLoc, evaluation(value));
  }
  void Else(SourceLocation loc, SourceLocation ifLoc) override {
    sibling(Arm::Else, loc, ifLoc, std::nullopt);
  }
  void Endif(SourceLocation loc, SourceLocation ifLoc) override {
    const auto directive = physical(loc);
    const auto first = physical(ifLoc);
    if (directive && first && *first < *directive && knownOpening(*first))
      evidence.ends.push_back({*first, *directive});
  }

  void SourceRangeSkipped(SourceRange range, SourceLocation stopLoc) override {
    const auto begin = physical(range.getBegin());
    const auto end = physical(range.getEnd());
    const auto stop = physical(stopLoc);
    if (!begin || !end || !stop || *begin >= *stop || *stop > *end)
      return;
    // LLVM 18.1.8 can report a skip to EOF before emitting the unterminated
    // directive error. It can also stop at a directive we don't observe.
    // Record the raw skip, but only use a witnessed same-group boundary to
    // prove an arm was skipped or entered.
    const auto it = byDirective.find(*stop);
    ConditionalArm *resumed =
        it == byDirective.end() ? nullptr : &evidence.arms[it->second];
    std::optional<unsigned> first;
    if (resumed && (resumed->kind == Arm::Else ||
                    (resumed->kind == Arm::Elif &&
                     resumed->selection == Selection::Selected)))
      first = resumed->opening;
    else if (!evidence.ends.empty() && evidence.ends.back().directive == *stop)
      first = evidence.ends.back().opening;
    evidence.skips.push_back({*begin, *end, *stop, first});
    if (!first)
      return;

    // The stop keyword is an excluded boundary, even when the raw range's
    // end includes that directive. Do not synthesize rows for unreported
    // siblings or nested conditionals passed by the skipping lexer.
    for (auto skipped = byDirective.lower_bound(*begin);
         skipped != byDirective.end() && skipped->first < *stop; ++skipped) {
      auto &arm = evidence.arms[skipped->second];
      if (arm.opening == *first && arm.selection == Selection::Unknown)
        arm.selection = Selection::NotSelected;
    }

    // Else fires before skipping a rejected else and also when leaving a
    // skip into an entered else. Only the latter stops at the else keyword.
    if (resumed && resumed->kind == Arm::Else &&
        resumed->selection == Selection::Unknown)
      resumed->selection = Selection::Selected;
  }

private:
  std::optional<unsigned> physical(SourceLocation loc) const {
    if (pp.getDiagnostics().hasErrorOccurred() || loc.isInvalid() ||
        !loc.isFileID() || !sm.isWrittenInMainFile(loc))
      return std::nullopt;
    return sm.getFileOffset(loc);
  }

  bool knownOpening(unsigned offset) const {
    const auto it = byDirective.find(offset);
    return it != byDirective.end() &&
           evidence.arms[it->second].opening == offset;
  }

  void add(Arm kind, unsigned first, unsigned directive,
           std::optional<Evaluation> value) {
    if (byDirective.try_emplace(directive, evidence.arms.size()).second)
      evidence.arms.push_back({kind, first, directive, value,
                               value == Evaluation::True ? Selection::Selected
                                                         : Selection::Unknown});
  }
  void opening(Arm kind, SourceLocation loc, Evaluation value) {
    if (const auto offset = physical(loc))
      add(kind, *offset, *offset, value);
  }
  void sibling(Arm kind, SourceLocation loc, SourceLocation ifLoc,
               std::optional<Evaluation> value) {
    const auto directive = physical(loc);
    const auto first = physical(ifLoc);
    if (directive && first && *first < *directive && knownOpening(*first))
      add(kind, *first, *directive, value);
  }

  const Preprocessor &pp;
  const SourceManager &sm;
  ProfileConditionalEvidence &evidence;
  std::map<unsigned, std::size_t> byDirective;
};

} // namespace

void registerConditionalCallbacks(clang::Preprocessor &pp,
                                  ProfileConditionalEvidence &evidence) {
  // Under either alternative PP mode an evaluation need not select/reject
  // the corresponding arm. This channel only understands normal selection.
  const auto &options = pp.getPreprocessorOpts();
  if (options.SingleFileParseMode || options.RetainExcludedConditionalBlocks)
    return;
  evidence.run = ConditionalRun::Prefix;
  pp.addPPCallbacks(std::make_unique<ConditionalCallbacks>(pp, evidence));
}

} // namespace lcm
