#ifndef LCM_CONDITIONAL_EVIDENCE_H
#define LCM_CONDITIONAL_EVIDENCE_H

#include <optional>
#include <vector>

namespace clang {
class Preprocessor;
}

namespace lcm {

enum class ConditionalRun { NotRun, Prefix, Completed };
enum class ConditionalArmKind { If, Ifdef, Ifndef, Elif, Else };
enum class ConditionalEvaluation { True, False, NotEvaluated };
enum class ConditionalSelection { Unknown, Selected, NotSelected };

// All coordinates are zero-based physical byte offsets in this run's main
// buffer, not presumed locations, projected macro locations, or source IDs.
struct ConditionalArm {
  ConditionalArmKind kind;
  unsigned opening;   // IfLoc; the arm's own directive for an opening arm.
  unsigned directive; // Directive keyword, not '#'.
  std::optional<ConditionalEvaluation> evaluation; // None for else.
  ConditionalSelection selection;
};

struct ConditionalSkip {
  unsigned begin; // Clang's SourceRangeSkipped start (the '#').
  unsigned end;   // Raw callback endpoint; may extend past the stop keyword.
  unsigned stop;  // Clang's second callback argument; can be at EOF.
  std::optional<unsigned> opening; // Only with a witnessed group boundary.
};

struct ConditionalEnd {
  unsigned opening;
  unsigned directive;
};

struct ProfileConditionalEvidence {
  ConditionalRun run = ConditionalRun::NotRun;
  // Callback observations only. Even Completed is not an inventory: Clang
  // can omit skipped siblings and nested directives. No record means unknown,
  // never NotSelected. Prefix is bounded by the first frontend error, not by
  // a guaranteed physical cutoff (the parser may have lexed ahead).
  std::vector<ConditionalArm> arms;
  std::vector<ConditionalSkip> skips;
  std::vector<ConditionalEnd> ends;
};

void registerConditionalCallbacks(clang::Preprocessor &pp,
                                  ProfileConditionalEvidence &evidence);

} // namespace lcm
#endif
