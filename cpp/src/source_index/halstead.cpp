#include "source_index/halstead.h"

#include "clang/Basic/TargetOptions.h"
#include "clang/Basic/TokenKinds.h"
#include "clang/Lex/LiteralSupport.h"
#include "clang/Lex/Token.h"
#include "llvm/ADT/APFloat.h"
#include "llvm/ADT/APInt.h"
#include "llvm/ADT/SmallString.h"

#include <algorithm>
#include <optional>
#include <set>
#include <utility>

namespace lcm {

namespace tok = clang::tok;

namespace {

// The operators that are one token: Clang's own canonical spelling tells a
// digraph from its token, and one spelling is one operator whether unary or
// binary (`*`, `&`, `-`, `+`).
bool isOperatorToken(tok::TokenKind kind) {
  switch (kind) {
  case tok::star:
  case tok::amp:
  case tok::plus:
  case tok::minus:
  case tok::arrow:
  case tok::period:
  case tok::exclaim:
  case tok::tilde:
  case tok::plusplus:
  case tok::minusminus:
  case tok::slash:
  case tok::percent:
  case tok::lessless:
  case tok::greatergreater:
  case tok::less:
  case tok::greater:
  case tok::lessequal:
  case tok::greaterequal:
  case tok::equalequal:
  case tok::exclaimequal:
  case tok::caret:
  case tok::pipe:
  case tok::ampamp:
  case tok::pipepipe:
  case tok::question:
  case tok::equal:
  case tok::starequal:
  case tok::slashequal:
  case tok::percentequal:
  case tok::plusequal:
  case tok::minusequal:
  case tok::lesslessequal:
  case tok::greatergreaterequal:
  case tok::ampequal:
  case tok::caretequal:
  case tok::pipeequal:
  case tok::l_square:
    return true;
  default:
    return false;
  }
}

// The string token kind that reads the same escapes as a character constant
// of this kind, with its prefix.
std::optional<std::pair<tok::TokenKind, const char *>>
stringKindOfCharacter(tok::TokenKind kind) {
  switch (kind) {
  case tok::char_constant:
    return std::pair{tok::string_literal, ""};
  case tok::wide_char_constant:
    return std::pair{tok::wide_string_literal, "L"};
  case tok::utf8_char_constant:
    return std::pair{tok::utf8_string_literal, "u8"};
  case tok::utf16_char_constant:
    return std::pair{tok::utf16_string_literal, "u"};
  case tok::utf32_char_constant:
    return std::pair{tok::utf32_string_literal, "U"};
  default:
    return std::nullopt;
  }
}

bool isStringToken(tok::TokenKind kind) {
  switch (kind) {
  case tok::string_literal:
  case tok::wide_string_literal:
  case tok::utf8_string_literal:
  case tok::utf16_string_literal:
  case tok::utf32_string_literal:
    return true;
  default:
    return false;
  }
}

const char *prefixOfString(tok::TokenKind kind) {
  switch (kind) {
  case tok::wide_string_literal:
    return "L";
  case tok::utf8_string_literal:
    return "u8";
  case tok::utf16_string_literal:
    return "u";
  case tok::utf32_string_literal:
    return "U";
  default:
    return "";
  }
}

} // namespace

HalsteadMeter::HalsteadMeter(const clang::SourceManager &sources,
                             clang::SourceLocation fileStart,
                             const clang::LangOptions &language,
                             clang::DiagnosticsEngine &diagnostics)
    : sources(sources), fileStart(fileStart), language(language),
      diagnostics(diagnostics), identifiers(language) {}

const clang::TargetInfo &HalsteadMeter::target() {
  if (!targetInfo) {
    // A fixed target, so a literal has the same value on every host.
    auto options = std::make_shared<clang::TargetOptions>();
    options->Triple = "x86_64-unknown-linux-gnu";
    targetInfo.reset(clang::TargetInfo::CreateTargetInfo(diagnostics, options));
  }
  return *targetInfo;
}

std::string HalsteadMeter::numericKey(const SourceToken &token) {
  const std::string spelling = token.spelling.str();
  clang::NumericLiteralParser parser(
      spelling, fileStart.getLocWithOffset(token.physicalStart), sources,
      language, target(), diagnostics);
  const std::string unreadable = "n!" + spelling;
  if (parser.hadError || parser.isFixedPointLiteral())
    return unreadable;
  // The type is what the suffix says; the value is the number, whatever
  // radix or digit separators wrote it.
  std::string type;
  type += parser.isImaginary ? 'i' : '-';
  if (parser.isIntegerLiteral()) {
    type += parser.isUnsigned ? 'u' : '-';
    type += parser.isLongLong ? "ll" : parser.isLong ? "l" : "-";
    llvm::APInt value(128, 0);
    if (parser.GetIntegerValue(value))
      return unreadable;
    llvm::SmallString<40> digits;
    value.toString(digits, 10, false);
    return "I" + type + ":" + std::string(digits);
  }
  const llvm::fltSemantics &semantics =
      parser.isHalf    ? llvm::APFloat::IEEEhalf()
      : parser.isFloat ? llvm::APFloat::IEEEsingle()
      : parser.isLong  ? llvm::APFloat::x87DoubleExtended()
                       : llvm::APFloat::IEEEdouble();
  llvm::APFloat value(semantics);
  parser.GetFloatValue(value);
  llvm::SmallString<64> bits;
  value.bitcastToAPInt().toString(bits, 16, false);
  type += parser.isHalf ? 'h' : parser.isFloat ? 'f' : parser.isLong ? 'l' : 'd';
  return "F" + type + ":" + std::string(bits);
}

// A character constant is read as the string of the same prefix and
// content, so that Clang's own escape rules decide its value.
std::string HalsteadMeter::textKey(const SourceToken &token) {
  const auto character = stringKindOfCharacter(token.kind);
  std::string literal = token.spelling.str();
  std::string prefix = character ? character->second : prefixOfString(token.kind);
  tok::TokenKind kind = character ? character->first : token.kind;
  if (character) {
    const auto open = literal.find('\'');
    const auto close = literal.rfind('\'');
    if (open == std::string::npos || close <= open)
      return "c!" + literal;
    std::string content;
    for (size_t i = open + 1; i < close; ++i) {
      if (literal[i] == '\\' && i + 1 < close) {
        content += literal[i++];
      } else if (literal[i] == '"') {
        content += '\\';
      }
      content += literal[i];
    }
    literal = prefix + "\"" + content + "\"";
  }
  clang::Token string;
  string.startToken();
  string.setKind(kind);
  string.setLocation(fileStart.getLocWithOffset(token.physicalStart));
  string.setLength(literal.size());
  string.setLiteralData(literal.data());
  clang::StringLiteralParser parser(string, sources, language, target(),
                                    &diagnostics);
  const char *tag = character ? "C" : "S";
  if (parser.hadError)
    return std::string(tag) + "!" + token.spelling.str();
  return std::string(tag) + prefix + ":" + parser.GetString().str();
}

std::string HalsteadMeter::literalKey(const SourceToken &token) {
  return token.kind == tok::numeric_constant ? numericKey(token)
                                             : textKey(token);
}

HalsteadCounts HalsteadMeter::measure(llvm::ArrayRef<SourceToken> tokens,
                                      const DefinitionAnchors &anchors) {
  const auto first =
      std::lower_bound(tokens.begin(), tokens.end(), anchors.declaration,
                       [](const SourceToken &token, size_t start) {
                         return token.physicalStart < start;
                       });
  const auto last =
      std::upper_bound(first, tokens.end(), anchors.bodyClose,
                       [](size_t start, const SourceToken &token) {
                         return start < token.physicalStart;
                       });
  const llvm::ArrayRef<SourceToken> range(first, last);

  HalsteadCounts counts;
  std::set<std::string> distinct;
  const auto count = [&](std::string key) {
    ++counts.length;
    distinct.insert(std::move(key));
  };
  // Is the previous token one a `(` follows as a call: a name that is not a
  // keyword, `)` or `]`?
  bool callable = false;
  for (size_t i = 0; i < range.size();) {
    if (const auto directive = directiveAt(range.drop_front(i))) {
      i += directive->tokens.size();
      continue;
    }
    const auto &token = range[i++];
    bool next = false;
    if (token.kind == tok::l_paren) {
      if (callable)
        count("o()");
    } else if (isOperatorToken(token.kind)) {
      count(std::string("o") + clang::tok::getPunctuatorSpelling(token.kind));
    } else if (token.kind == tok::raw_identifier) {
      if (token.spelling == "sizeof") {
        count("osizeof");
      } else if (token.spelling == "_Alignof" || token.spelling == "alignof") {
        count("o_Alignof");
      } else if (identifiers.get(token.spelling).getTokenID() ==
                 tok::identifier) {
        count("i" + token.spelling.str());
        next = true;
      }
    } else if (token.kind == tok::numeric_constant ||
               isStringToken(token.kind) ||
               stringKindOfCharacter(token.kind)) {
      count("l" + literalKey(token));
    }
    callable = next || token.kind == tok::r_paren || token.kind == tok::r_square;
  }
  counts.vocabulary = static_cast<int64_t>(distinct.size());
  return counts;
}

} // namespace lcm
