#include "source_index/directives.h"

#include "llvm/ADT/STLExtras.h"
#include "llvm/ADT/SmallVector.h"
#include "llvm/ADT/StringSet.h"
#include "llvm/ADT/StringSwitch.h"

#include <algorithm>

namespace lcm {

namespace tok = clang::tok;

std::optional<Directive> directiveAt(llvm::ArrayRef<SourceToken> remaining) {
  if (remaining.empty() || remaining.front().kind != tok::hash ||
      !remaining.front().startOfLine)
    return std::nullopt;
  size_t end = 1;
  while (end < remaining.size() && !remaining[end].startOfLine)
    ++end;
  const auto kind =
      end == 1 ? DirectiveKind::Other
               : llvm::StringSwitch<DirectiveKind>(remaining[1].spelling)
                     .Case("if", DirectiveKind::If)
                     .Case("ifdef", DirectiveKind::Ifdef)
                     .Case("ifndef", DirectiveKind::Ifndef)
                     .Case("elif", DirectiveKind::Elif)
                     .Cases("elifdef", "elifndef", DirectiveKind::ElifDefined)
                     .Case("else", DirectiveKind::Else)
                     .Case("define", DirectiveKind::Define)
                     .Case("endif", DirectiveKind::Endif)
                     .Default(DirectiveKind::Other);
  return Directive{kind, remaining.take_front(end)};
}

namespace {

// Identifiers an #if/#elif expression depends on. `defined` and the `__has_*`
// operators are not macro names; the operand of `__has_include` is a header
// name, whose raw tokens (`<a.h>`) are not identifiers.
void collectDependencies(llvm::ArrayRef<SourceToken> operands,
                         llvm::StringSet<> &names) {
  for (size_t i = 0; i < operands.size(); ++i) {
    const auto &token = operands[i];
    if (token.kind != tok::raw_identifier || token.spelling == "defined")
      continue;
    if (token.spelling == "__has_include" ||
        token.spelling == "__has_include_next") {
      int depth = 0;
      for (++i; i < operands.size(); ++i) {
        depth += operands[i].kind == tok::l_paren;
        depth -= operands[i].kind == tok::r_paren;
        if (depth <= 0 && operands[i].kind != tok::l_paren)
          break;
      }
      continue;
    }
    if (!token.spelling.starts_with("__has_"))
      names.insert(token.spelling);
  }
}

// The one conditional-directive scan behind P_COMPLEXITY, PP_BRANCH_COUNT,
// PP_ELIF_COUNT and PP_DEPTH. A whole file (`diagnostics` set) must be
// balanced and reports what is not. A function range (`diagnostics` null)
// counts only the groups that start inside it: an #else/#elif/#endif of a
// group opened outside the range is not an error and opens nothing, and a
// group still open at the end of the range is closed by the range.
PreprocessorMetrics
scanConditionals(llvm::ArrayRef<SourceToken> tokens,
                 std::vector<SourceDiagnostic> *diagnostics) {
  struct Choice {
    Position start;
    bool hasElse;
  };
  std::vector<Choice> choices;
  PreprocessorMetrics pp;
  llvm::StringSet<> dependencies;
  int64_t logicalOperators = 0;
  bool badStructure = false;
  bool missingOperand = false;
  auto malformed = [&](SourceRange range, const char *message, bool &flag) {
    flag = true;
    if (diagnostics)
      diagnostics->push_back({"malformed_pp_conditional", message, range});
  };

  for (size_t i = 0; i < tokens.size();) {
    const auto directive = directiveAt(tokens.drop_front(i));
    if (!directive) {
      ++i;
      continue;
    }
    i += directive->tokens.size();
    ++pp.directives;
    const auto kind = directive->kind;
    switch (kind) {
    case DirectiveKind::If:
    case DirectiveKind::Ifdef:
    case DirectiveKind::Ifndef:
      ++pp.branches;
      choices.push_back({directive->range().start, false});
      pp.depth = std::max(pp.depth, static_cast<int64_t>(choices.size()));
      break;
    case DirectiveKind::Elif:
    case DirectiveKind::ElifDefined:
      ++pp.elifs;
      [[fallthrough]];
    case DirectiveKind::Else:
      if (choices.empty()) {
        if (diagnostics)
          malformed(directive->range(),
                    "Conditional arm without an opening directive",
                    badStructure);
      } else if (choices.back().hasElse) {
        malformed(directive->range(), "Conditional arm after #else",
                  badStructure);
      } else if (kind == DirectiveKind::Else) {
        choices.back().hasElse = true;
      }
      break;
    case DirectiveKind::Endif:
      if (choices.empty()) {
        if (diagnostics)
          malformed(directive->range(), "#endif without an opening directive",
                    badStructure);
      } else
        choices.pop_back();
      break;
    case DirectiveKind::Define:
      ++pp.definitions;
      break;
    case DirectiveKind::Other:
      break;
    }

    if (kind == DirectiveKind::If || kind == DirectiveKind::Elif) {
      const auto operands = directive->operands();
      if (operands.empty())
        malformed(directive->range(), "Missing conditional expression",
                  missingOperand);
      for (const auto &token : operands)
        if (token.kind == tok::ampamp || token.kind == tok::pipepipe)
          ++logicalOperators;
      collectDependencies(operands, dependencies);
    } else if (kind == DirectiveKind::Ifdef || kind == DirectiveKind::Ifndef ||
               kind == DirectiveKind::ElifDefined) {
      const auto operands = directive->operands();
      if (operands.empty() || operands.front().kind != tok::raw_identifier)
        malformed(directive->range(), "Missing macro identifier",
                  missingOperand);
      else
        dependencies.insert(operands.front().spelling);
    }
  }

  if (diagnostics)
    for (const auto &choice : choices)
      malformed({choice.start, tokens.back().range.end},
                "Conditional directive not closed by #endif", badStructure);

  pp.dependencies = static_cast<int64_t>(dependencies.size());
  pp.complexity = 1 + pp.branches + pp.elifs + logicalOperators;
  pp.depthReason = badStructure ? "ambiguous_source_range" : nullptr;
  pp.complexityReason =
      missingOperand ? "ambiguous_source_range" : pp.depthReason;
  return pp;
}

} // namespace

void countPreprocessorStructure(llvm::ArrayRef<SourceToken> tokens,
                                SourceIndex &result) {
  result.pp = scanConditionals(tokens, &result.diagnostics);
}

std::vector<ConditionalArm>
collectConditionalArms(llvm::ArrayRef<SourceToken> tokens, std::size_t end) {
  std::vector<ConditionalArm> result;
  for (size_t i = 0; i < tokens.size();) {
    const auto directive = directiveAt(tokens.drop_front(i));
    if (!directive) {
      ++i;
      continue;
    }
    const auto hash = tokens[i].physicalStart;
    i += directive->tokens.size();
    switch (directive->kind) {
    case DirectiveKind::If:
    case DirectiveKind::Ifdef:
    case DirectiveKind::Ifndef:
    case DirectiveKind::Elif:
    case DirectiveKind::ElifDefined:
    case DirectiveKind::Else:
      result.push_back(
          {hash, i < tokens.size() ? tokens[i].physicalStart : end});
      break;
    default:
      break;
    }
  }
  return result;
}

ArmLines collectArmLines(llvm::ArrayRef<SourceToken> tokens,
                         std::size_t lineCount) {
  ArmLines result{std::vector<bool>(lineCount, false),
                  std::vector<bool>(lineCount, false), false};
  struct Open {
    // The first line of the current arm's body (zero-based).
    std::size_t body;
    bool firstGroup;
  };
  std::vector<Open> groups;
  bool topLevelSeen = false;
  const auto close = [&](const Open &group, std::size_t end) {
    for (auto line = group.body; line < end; ++line) {
      result.inAnyArm[line] = true;
      if (!group.firstGroup)
        result.outsideFirstGroup[line] = true;
    }
  };
  for (size_t i = 0; i < tokens.size();) {
    const auto directive = directiveAt(tokens.drop_front(i));
    if (!directive) {
      ++i;
      continue;
    }
    // `range` positions are one-based lines: the last line of the directive,
    // as an index, is the first line after it.
    const std::size_t firstLine = directive->range().start[0] - 1;
    const std::size_t after = directive->range().end[0];
    switch (directive->kind) {
    case DirectiveKind::If:
    case DirectiveKind::Ifdef:
    case DirectiveKind::Ifndef:
      if (i == 0 && directive->kind != DirectiveKind::Ifdef)
        result.opensWithGuardShape = true;
      groups.push_back({after, groups.empty() && !topLevelSeen});
      topLevelSeen = true;
      break;
    case DirectiveKind::Elif:
    case DirectiveKind::ElifDefined:
    case DirectiveKind::Else:
      if (!groups.empty()) {
        close(groups.back(), firstLine);
        groups.back().body = after;
      }
      break;
    case DirectiveKind::Endif:
      if (!groups.empty()) {
        close(groups.back(), firstLine);
        groups.pop_back();
      }
      break;
    default:
      break;
    }
    i += directive->tokens.size();
  }
  for (const auto &group : groups)
    close(group, lineCount);
  return result;
}

namespace {

// ADR-032 M_MULTIPLE_EVALUATION_COUNT: the parameters written at two or more
// positions of the replacement list `body` that are not operands of `#`
// (stringizing) or `##` (pasting); such positions do not evaluate the argument.
int64_t multiplyEvaluated(llvm::ArrayRef<llvm::StringRef> parameters,
                          llvm::ArrayRef<SourceToken> body) {
  llvm::SmallVector<unsigned, 8> positions(parameters.size(), 0);
  for (size_t i = 0; i < body.size(); ++i) {
    if (body[i].kind != tok::raw_identifier)
      continue;
    const auto *parameter = llvm::find(parameters, body[i].spelling);
    if (parameter == parameters.end())
      continue;
    const bool operand =
        (i > 0 && (body[i - 1].kind == tok::hash ||
                   body[i - 1].kind == tok::hashhash)) ||
        (i + 1 < body.size() && body[i + 1].kind == tok::hashhash);
    if (!operand)
      ++positions[parameter - parameters.begin()];
  }
  return llvm::count_if(positions, [](unsigned n) { return n >= 2; });
}

} // namespace

MacroHead macroHead(llvm::ArrayRef<SourceToken> operands) {
  MacroHead head;
  // C17 6.10.3: function-like when `(` follows the name without whitespace.
  if (operands.size() < 2 || operands[1].kind != tok::l_paren ||
      operands[1].leadingSpace)
    return head;
  head.functionLike = true;
  int64_t parameters = 0;
  for (head.body = 2; head.body < operands.size(); ++head.body) {
    const auto kind = operands[head.body].kind;
    if (kind == tok::r_paren) {
      head.parameters = parameters;
      ++head.body;
      break;
    }
    // A parameter starts at an identifier or `...` (`name...` is one).
    if (parameters == 0 || operands[head.body - 1].kind == tok::comma) {
      parameters += kind != tok::comma;
      if (kind == tok::raw_identifier)
        head.names.push_back(operands[head.body].spelling);
      else if (kind == tok::ellipsis)
        head.names.push_back("__VA_ARGS__");
    }
  }
  return head;
}

std::vector<SourceMacro>
collectMacroDefinitions(llvm::ArrayRef<SourceToken> tokens) {
  std::vector<SourceMacro> result;
  for (size_t i = 0; i < tokens.size();) {
    const auto directive = directiveAt(tokens.drop_front(i));
    if (!directive) {
      ++i;
      continue;
    }
    i += directive->tokens.size();
    const auto operands = directive->operands();
    if (directive->kind != DirectiveKind::Define || operands.empty() ||
        operands.front().kind != tok::raw_identifier)
      continue;
    const auto &name = operands.front();
    SourceMacro definition{name.spelling.str(),
                           name.range.start,
                           name.rawStart,
                           directive->range(),
                           false,
                           std::nullopt,
                           0,
                           0,
                           0};
    const auto head = macroHead(operands);
    definition.functionLike = head.functionLike;
    definition.parameters = head.parameters;
    const auto body = head.body;
    if (body < operands.size()) {
      definition.bodyBegin = operands[body].physicalStart;
      definition.bodyEnd = operands.back().physicalEnd;
    }
    if (definition.parameters)
      definition.multipleEvaluation =
          multiplyEvaluated(head.names, operands.drop_front(body));
    result.push_back(std::move(definition));
  }
  return result;
}

PreprocessorMetrics
measureFunctionPreprocessor(llvm::ArrayRef<SourceToken> tokens,
                            const DefinitionAnchors &anchors) {
  const auto byStart = [](const SourceToken &token, size_t start) {
    return token.physicalStart < start;
  };
  const auto first =
      std::lower_bound(tokens.begin(), tokens.end(), anchors.declaration, byStart);
  const auto last = std::lower_bound(first, tokens.end(), anchors.bodyClose, byStart);
  return scanConditionals(llvm::ArrayRef<SourceToken>(first, last), nullptr);
}

} // namespace lcm
