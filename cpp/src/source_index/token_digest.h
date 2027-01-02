#ifndef LCM_SOURCE_INDEX_TOKEN_DIGEST_H
#define LCM_SOURCE_INDEX_TOKEN_DIGEST_H

#include "clang/Basic/TokenKinds.h"
#include "llvm/ADT/StringExtras.h"
#include "llvm/ADT/StringRef.h"
#include "llvm/Support/SHA256.h"

#include <array>
#include <cstdint>
#include <string>

namespace lcm {

// ADR-119: the SHA-256 of a sequence of tokens, each by its kind and its
// spelling, and of marks between them. Every entry starts with its tag and a
// spelling with its length, so two sequences never give the same bytes.
class TokenDigest {
public:
  enum class Mark : char {
    DirectiveEnd = 'E',    // A directive ends here.
    FunctionLike = 'F',    // The next `(` opens a `#define`'s parameters.
    DirectiveWithin = 'D', // A directive is written inside the declaration.
  };

  void token(clang::tok::TokenKind kind, llvm::StringRef spelling) {
    entry('T', clang::tok::getTokenName(kind));
    text(spelling);
  }
  // A token an expansion of the builtin macro `name` gave.
  void builtin(llvm::StringRef name) { entry('B', name); }
  void mark(Mark mark) {
    const char tag = static_cast<char>(mark);
    hash.update(llvm::StringRef(&tag, 1));
  }

  std::string finish() {
    return "sha256:" + llvm::toHex(hash.final(), /*LowerCase=*/true);
  }

private:
  void entry(char tag, llvm::StringRef value) {
    hash.update(llvm::StringRef(&tag, 1));
    text(value);
  }
  void text(llvm::StringRef value) {
    const auto size = static_cast<std::uint32_t>(value.size());
    const std::array<std::uint8_t, 4> length{
        static_cast<std::uint8_t>(size), static_cast<std::uint8_t>(size >> 8),
        static_cast<std::uint8_t>(size >> 16),
        static_cast<std::uint8_t>(size >> 24)};
    hash.update(length);
    hash.update(value);
  }

  llvm::SHA256 hash;
};

} // namespace lcm

#endif
