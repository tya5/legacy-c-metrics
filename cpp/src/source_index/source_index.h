#ifndef LCM_SOURCE_INDEX_SOURCE_INDEX_H
#define LCM_SOURCE_INDEX_SOURCE_INDEX_H

#include "llvm/ADT/StringRef.h"

#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace lcm {

struct LineMetrics {
  int64_t loc = 0;
  int64_t bloc = 0;
  int64_t cloc = 0;
  int64_t sloc = 0;
};

struct PreprocessorMetrics {
  int64_t branches = 0;
  int64_t elifs = 0;
  int64_t depth = 0;
  // Logical directives, continued physical lines counted once (PP_DIRECTIVE_DENSITY).
  int64_t directives = 0;
  // M_DEFINITION_COUNT: #define directives in every arm, redefinitions included.
  int64_t definitions = 0;
  // PP_DEPENDENCY_COUNT: distinct identifiers in #if/#elif expressions and
  // #ifdef/#ifndef operands (not `defined`, not `__has_*` operators).
  int64_t dependencies = 0;
  int64_t complexity = 1;
  const char *depthReason = nullptr;
  const char *complexityReason = nullptr;
};

using Position = std::array<uint32_t, 2>;
struct SourceRange {
  Position start;
  Position end;
};
enum class ComplexityFailureKind {
  UnprovenSyntax,
  VaryingRole,
  StateLimit,
  FrameLimit
};
struct ComplexityFailure {
  ComplexityFailureKind kind;
  SourceRange range;
};
// The scanner's counts. S_COMPLEXITY = 1 + branches + loops + conditions
// (ADR-004); returns and nesting are separate S metrics of the same scan.
struct BranchComplexity {
  static constexpr std::string_view formula = "LCM-BC-v1";
  std::optional<int64_t> value;
  std::optional<ComplexityFailure> failure;
  // Valid only when `value` is set.
  int64_t branches = 0;
  int64_t loops = 0;
  int64_t conditions = 0;
  int64_t returns = 0;
  int64_t nesting = 0;
  // ADR-030 STATEMENT_COUNT.
  int64_t statements = 0;
  // ADR-043 CONTINUATION_COUNT.
  int64_t continuations = 0;
  // ADR-039 COGNITIVE_COMPLEXITY; valid only when `value` is set. Unknown
  // (`cognitiveVaries` holds the first token) when a token's points differ
  // between the combinations of arms that read it.
  int64_t cognitive = 0;
  std::optional<SourceRange> cognitiveVaries;
};
// Zero-based starts of physical tokens, never presumed locations or the
// inclusive ends of the corresponding SourceRange.
struct DefinitionAnchors {
  std::size_t declaration;
  std::size_t name;
  std::size_t bodyOpen;
  std::size_t bodyClose;
};
// ADR-022: where the body braces are written in the file; the pair identifies
// a function.
struct WrittenBraces {
  Position open;
  Position close;
};

// ADR-025 R2: what a profile must select for a (`{`, `}`) pair to be a function
// of it. A formula over the file's `arms`, stored as nodes whose operands have
// smaller indexes; `kNoCondition` stands for "always".
//   Arm:    `arm` is selected and `first` holds.
//   NotArm: `arm` is not selected and `first` holds.
//   Join:   `first` or `second` holds (arm combinations that form the same pair).
constexpr std::uint32_t kNoCondition = 0xffffffffu;
enum class PairConditionKind : std::uint8_t { Arm, NotArm, Join };
struct PairCondition {
  PairConditionKind kind;
  std::uint32_t first;
  std::uint32_t second;
  std::uint32_t arm;
};

struct SourceFunction {
  // ADR-025 R3: null when the heads that meet at the body's `{` name the
  // function differently.
  std::optional<std::string> name;
  // The distinct names the heads give, in reading order, when `name` is null
  // (two or more); empty otherwise (Issue #71).
  std::vector<std::string> armNames;
  std::string signature;
  std::vector<Position> conditionPath;
  SourceRange range;
  WrittenBraces braces;
  BranchComplexity complexity;
  // PARAMETER_COUNT: `(void)` and `()` are 0 and `...` is not counted. Unknown
  // when the heads that meet at the `{` give different lists, or a conditional
  // group is inside the list (ADR-025 R3).
  std::optional<int64_t> parameters;
  DefinitionAnchors anchors;
  // Where the name is written in each head, as `anchors.name`.
  std::vector<std::size_t> headNames;
  // Conditional directives inside the range; `directives` is not used here.
  PreprocessorMetrics pp;
  // ADR-052 HALSTEAD_VOLUME: the operator and operand counts of the range.
  int64_t halsteadLength = 0;
  int64_t halsteadVocabulary = 0;
  // ADR-052 MAINTAINABILITY_INDEX: the SLOC lines of the range's lines.
  int64_t rangeSloc = 0;
  // ADR-027: the conditional arms that start inside the range, as indexes
  // [begin, end) into the file's `arms`.
  std::size_t armsBegin = 0;
  std::size_t armsEnd = 0;
  // ADR-025 R2: the node of the file's `pairConditions` that says which arms
  // make this pair a function.
  std::uint32_t condition = kNoCondition;
  // ADR-119: the fingerprint of the range's written tokens.
  std::string written;
};
// ADR-054: what the members of a struct/union definition show in the
// unexpanded source.
struct RecordShape {
  int64_t members = 0;
  // The most `*` and the most `[ ... ]` written in one member's declarator.
  int64_t pointers = 0;
  int64_t dimensions = 0;
};
// A `struct`/`union` definition with a body (ADR-054), nested ones and those
// inside function bodies included.
struct SourceRecord {
  bool isUnion = false;
  // The tag; none when anonymous.
  std::optional<std::string> name;
  // The `struct`/`union` keyword, which with the file identifies the record.
  Position position;
  // The keyword to the body's `}`.
  SourceRange range;
  // None when a member's declarators cannot be told.
  std::optional<RecordShape> shape;
  // ADR-082: the `typedef` names its own declaration gives it, in reading
  // order; none when they cannot be told.
  std::optional<std::vector<std::string>> aliases;
};
struct SourceDiagnostic {
  const char *code;
  std::string message;
  SourceRange range;
};
// The first place where the scan could not establish a function boundary
// (ADR-019). A function there has no record, so the file's function set is
// not known and its function aggregates are unknown for this reason.
enum class BoundaryLoss {
  None,
  StateLimit,  // too many distinct structural states; the rest is not scanned
  Ambiguous,   // no unique range for a function-shaped body
  Unsupported  // a body whose declarator is not a supported function head
};
// ADR-027: a conditional arm, the range an #if/#ifdef/#ifndef/#elif/#else
// starts. `hash` is the directive's `#` (physical start); `body` is where the
// arm's lines begin: the next token after the directive, or the end of the
// file.
struct ConditionalArm {
  std::size_t hash;
  std::size_t body;
};
// A `#define` directive (ADR-026): one per directive in every arm,
// redefinitions included (the M_DEFINITION_COUNT set, with a name).
struct SourceMacro {
  std::string name;
  // The name token: its position, and the byte offset where Clang locates it
  // (the start of its raw extent, leading line splices included).
  Position namePosition;
  std::size_t nameOffset;
  // `#` .. the directive's last token, continued lines included.
  SourceRange range;
  bool functionLike;
  // M_PARAMETER_COUNT of a function-like macro (`...` and `name...` count
  // one); none when its parameter list is not closed.
  std::optional<int64_t> parameters;
  // ADR-032 M_MULTIPLE_EVALUATION_COUNT, when `parameters` is known: the
  // parameters (`__VA_ARGS__` included) written at two or more positions of
  // the replacement list that are not operands of `#` or `##`.
  int64_t multipleEvaluation;
  // The replacement list as physical bytes [begin, end); empty without one.
  std::size_t bodyBegin;
  std::size_t bodyEnd;
};

// ADR-047: the SLOC lines inside a conditional arm, each line once.
struct ConditionalLines {
  // Inside an arm of any conditional group.
  int64_t inAnyArm = 0;
  // Inside an arm of a group other than the first top-level group of the
  // file; the value of `inAnyArm` when that group is the file's include guard.
  int64_t outsideFirstGroup = 0;
  // The file's first token opens an `#if` or `#ifndef` group, the only shape
  // of an include guard; Clang decides whether it is one.
  bool opensWithGuardShape = false;
};

// ADR-102: an identifier written in the file where it can name a variable or a
// function: outside directives or in a `#define`'s replacement list.
struct WrittenIdentifier {
  std::string name;
  uint32_t line;
  // The byte offset where Clang locates the token.
  uint32_t offset;
  // The function (its index in `functions`) whose range holds it.
  std::optional<uint32_t> function;
};

// ADR-114: the written identifiers `[begin, end)` (indices in `identifiers`)
// are the ones in the replacement list of one `#define` of `name`.
struct MacroBody {
  std::string name;
  uint32_t begin;
  uint32_t end;
};

// ADR-119: the written tokens of one outer declaration or one directive line
// outside functions, by their lines and their fingerprint.
struct OutsideElement {
  uint32_t startLine;
  uint32_t endLine;
  std::string sha256;
};

struct SourceIndex {
  LineMetrics lines;
  ConditionalLines conditional;
  PreprocessorMetrics pp;
  std::vector<SourceMacro> macros;
  std::vector<ConditionalArm> arms; // in source order
  std::vector<PairCondition> pairConditions;
  std::vector<SourceFunction> functions;
  BoundaryLoss boundaries = BoundaryLoss::None;
  std::vector<SourceRecord> records;
  // A definition's body braces do not pair the same way in every arm: it has
  // no record, so the file's record set is not known (ADR-054).
  bool recordsUndetermined = false;
  std::vector<WrittenIdentifier> identifiers; // in source order
  std::vector<MacroBody> macroBodies; // in source order, none empty
  std::vector<OutsideElement> outside; // in source order
  std::vector<SourceDiagnostic> diagnostics;
};

/// Classifies the physical lines of `text` (ADR-004 "基本行・関数カウント") by
/// raw-lexing it as GNU C17 with comments retained (ADR-006).
/// The same unexpanded token stream is used for P and function boundaries.
SourceIndex indexSource(llvm::StringRef text);

} // namespace lcm

#endif
