#include "source_index/source_index.h"
#include "source_index/fingerprints.h"
#include "source_index/function_boundaries.h"
#include "source_index/halstead.h"
#include "source_index/identifiers.h"
#include "source_index/physical_token.h"
#include "source_index/records.h"

#include "clang/Basic/Diagnostic.h"
#include "clang/Basic/DiagnosticIDs.h"
#include "clang/Basic/DiagnosticOptions.h"
#include "clang/Basic/FileManager.h"
#include "clang/Basic/LangOptions.h"
#include "clang/Basic/LangStandard.h"
#include "clang/Basic/SourceManager.h"
#include "clang/Basic/TokenKinds.h"
#include "clang/Lex/Lexer.h"
#include "clang/Lex/Token.h"
#include "llvm/Support/MemoryBuffer.h"
#include "llvm/TargetParser/Triple.h"

#include <algorithm>
#include <cstdint>
#include <deque>
#include <limits>
#include <stdexcept>
#include <string>
#include <vector>

namespace lcm {

SourceIndex indexSource(llvm::StringRef text) {
  SourceIndex result;
  auto &metrics = result.lines;
  if (text.empty())
    return result;
  // Offsets are kept in 32 bits, like the columns of a Position.
  if (text.size() > std::numeric_limits<std::uint32_t>::max())
    throw std::length_error("a source file of 4 GiB or more");

  // Newlines are LF and CRLF only; a lone CR is whitespace inside a line.
  // Clang would end a line at a lone CR, so it is replaced by a space (same
  // length, offsets are preserved).
  std::string buffer = text.str();
  for (size_t i = 0; i < buffer.size(); ++i) {
    if (buffer[i] == '\r' && !(i + 1 < buffer.size() && buffer[i + 1] == '\n'))
      buffer[i] = ' ';
  }

  // Offsets of the first byte of each physical line. A trailing newline does
  // not start an extra line.
  std::vector<size_t> lineStarts{0};
  for (size_t i = 0; i + 1 < buffer.size(); ++i) {
    if (buffer[i] == '\n')
      lineStarts.push_back(i + 1);
  }
  metrics.loc = static_cast<int64_t>(lineStarts.size());
  auto lineOf = [&](size_t offset) {
    return static_cast<size_t>(
        std::upper_bound(lineStarts.begin(), lineStarts.end(), offset) -
        lineStarts.begin() - 1);
  };

  clang::LangOptions langOptions;
  std::vector<std::string> includes;
  clang::LangOptions::setLangDefaults(langOptions, clang::Language::C,
                                      llvm::Triple(), includes,
                                      clang::LangStandard::lang_gnu17);

  clang::DiagnosticsEngine diagnostics(
      llvm::IntrusiveRefCntPtr<clang::DiagnosticIDs>(new clang::DiagnosticIDs),
      llvm::IntrusiveRefCntPtr<clang::DiagnosticOptions>(
          new clang::DiagnosticOptions),
      new clang::IgnoringDiagConsumer);
  clang::FileManager fileManager{clang::FileSystemOptions{}};
  clang::SourceManager sourceManager(diagnostics, fileManager);
  // The lexer reads `buffer` itself, which outlives the SourceManager.
  clang::FileID fileId = sourceManager.createFileID(
      llvm::MemoryBuffer::getMemBuffer(buffer, "input"));

  // The raw tokens of the whole file, comments retained.
  auto lexFile = [&](auto &&visit) {
    clang::Lexer lexer(fileId, sourceManager.getBufferOrFake(fileId),
                       sourceManager, langOptions);
    lexer.SetCommentRetentionState(true);
    clang::Token token;
    while (true) {
      lexer.LexFromRawLexer(token);
      if (token.is(clang::tok::eof))
        break;
      visit(token);
    }
  };

  // First pass: the physical lines the tokens cover, and the number of token
  // records, so that their array is allocated once at its size.
  std::vector<bool> hasCode(lineStarts.size(), false);
  std::vector<bool> hasComment(lineStarts.size(), false);
  std::size_t records = 0;
  lexFile([&](const clang::Token &token) {
    const size_t start = sourceManager.getFileOffset(token.getLocation());
    const size_t last = start + token.getLength() - 1;
    std::vector<bool> &covered =
        token.is(clang::tok::comment) ? hasComment : hasCode;
    const auto lastLine = lineOf(last);
    for (size_t line = lineOf(start); line <= lastLine; ++line)
      covered[line] = true;
    if (!token.is(clang::tok::comment))
      ++records;
  });

  std::deque<std::string> cleanedSpellings;
  std::vector<SourceToken> tokens;
  tokens.reserve(records);
  auto position = [&](size_t offset, size_t line) -> Position {
    return {static_cast<uint32_t>(line + 1),
            static_cast<uint32_t>(offset - lineStarts[line] + 1)};
  };
  bool commentAtLineStart = false;
  bool afterComment = false;
  lexFile([&](const clang::Token &token) {
    // Retaining the comment for CLOC also consumes Clang's StartOfLine flag.
    // In the directive view, a comment is whitespace: transfer that flag to
    // the next non-comment token (without counting newlines inside a comment).
    if (token.is(clang::tok::comment)) {
      commentAtLineStart |= token.isAtStartOfLine();
      afterComment = true;
      return;
    }
    const size_t start = sourceManager.getFileOffset(token.getLocation());
    const size_t last = start + token.getLength() - 1;
    llvm::StringRef spelling(buffer.data() + start, token.getLength());
    if (token.needsCleaning()) {
      cleanedSpellings.push_back(
          clang::Lexer::getSpelling(token, sourceManager, langOptions));
      spelling = cleanedSpellings.back();
    }
    // Clang can include leading phase-2 splices in the raw token extent.
    // Keep that extent for physical line counts; for the declaration start,
    // use the first byte that actually belongs to the written token.
    const size_t first =
        start + (token.needsCleaning()
                     ? leadingSpliceBytes(
                           llvm::StringRef(buffer).slice(start, last + 1))
                     : 0);
    tokens.push_back(
        {spelling,
         {position(first, lineOf(first)), position(last, lineOf(last))},
         static_cast<std::uint32_t>(first),
         static_cast<std::uint32_t>(start),
         static_cast<std::uint32_t>(last + 1),
         token.getKind(),
         commentAtLineStart || token.isAtStartOfLine(),
         afterComment || token.hasLeadingSpace()});
    commentAtLineStart = false;
    afterComment = false;
  });

  for (size_t line = 0; line < lineStarts.size(); ++line) {
    const size_t end =
        line + 1 < lineStarts.size() ? lineStarts[line + 1] : buffer.size();
    // Some physical characters (for example a standalone escaped newline)
    // are consumed by the lexer without forming a token. They still make a
    // physical line non-blank if they are not whitespace.
    if (hasCode[line] || hasComment[line] ||
        !llvm::StringRef(buffer).slice(lineStarts[line], end).trim().empty())
      ++metrics.bloc;
    if (hasComment[line])
      ++metrics.cloc;
    if (hasCode[line])
      ++metrics.sloc;
  }
  // ADR-047: the SLOC lines inside a conditional arm.
  {
    const auto arms = collectArmLines(tokens, lineStarts.size());
    for (size_t line = 0; line < lineStarts.size(); ++line) {
      if (!hasCode[line])
        continue;
      result.conditional.inAnyArm += arms.inAnyArm[line];
      result.conditional.outsideFirstGroup += arms.outsideFirstGroup[line];
    }
    result.conditional.opensWithGuardShape = arms.opensWithGuardShape;
  }
  // P scans every directive even if the function scanner reaches its limit.
  countPreprocessorStructure(tokens, result);
  result.macros = collectMacroDefinitions(tokens);
  result.arms = collectConditionalArms(tokens, text.size());
  findFunctions(tokens, result);
  fingerprintTokens(tokens, result);
  findRecords(tokens, langOptions, result);
  collectIdentifiers(tokens, langOptions, result);
  // ADR-052: the SLOC lines of a function's lines, from running counts.
  std::vector<int64_t> codeLinesBefore(lineStarts.size() + 1, 0);
  for (size_t line = 0; line < lineStarts.size(); ++line)
    codeLinesBefore[line + 1] = codeLinesBefore[line] + (hasCode[line] ? 1 : 0);
  HalsteadMeter halstead(sourceManager, sourceManager.getLocForStartOfFile(fileId),
                         langOptions, diagnostics);
  for (auto &function : result.functions) {
    function.pp = measureFunctionPreprocessor(tokens, function.anchors);
    const auto counts = halstead.measure(tokens, function.anchors);
    function.halsteadLength = counts.length;
    function.halsteadVocabulary = counts.vocabulary;
    function.rangeSloc = codeLinesBefore[function.range.end[0]] -
                         codeLinesBefore[function.range.start[0] - 1];
    // The same range as the function's P: arms whose `#` lies in it.
    const auto at = [&](std::size_t offset) {
      return static_cast<std::size_t>(
          std::lower_bound(result.arms.begin(), result.arms.end(), offset,
                           [](const ConditionalArm &arm, std::size_t start) {
                             return arm.hash < start;
                           }) -
          result.arms.begin());
    };
    function.armsBegin = at(function.anchors.declaration);
    function.armsEnd =
        std::max(function.armsBegin, at(function.anchors.bodyClose));
  }
  std::stable_sort(result.diagnostics.begin(), result.diagnostics.end(),
                   [](const auto &a, const auto &b) {
                     return a.range.start < b.range.start;
                   });
  return result;
}

} // namespace lcm
