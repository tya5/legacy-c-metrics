# Restricted FILE evidence (#48)

This is a source-path audit and native contrast for #42, GNU C17 and
`llvmorg-18.1.8`. It reuses #37's observer, not a second lexer, an extra parse,
or control of a Clang entry. The version fixes the code being audited; a clean
run does not establish absence. `CapabilityAuditMissing` stays in every
qualification and FILE token candidates remain independent proof gaps.

| Channel or supply edge | LLVM 18.1.8 path and scope |
| --- | --- |
| PP FILE macros | `Lex/Preprocessor.cpp:780–814` selects a real expansion; `Lex/PPMacroExpansion.cpp:488–494` calls `MacroExpands` for the builtin definition before calling `ExpandBuiltinMacro`. `:1542–1575` recognizes FILE/BASE_FILE/FILE_NAME by the registered identifiers. The existing observer tests the actual macro definition's `isBuiltinMacro`, not the spelling alone. Skipped arms, `defined`, shadowing, and a user macro named `__FILE__` are not actual builtin expansions. A builtin can expand inside macro argument pre-expansion even if a later macro discards its result. |
| Ordinary tokens; macro-body, argument and paste | `Lex/Lexer.cpp`'s `LexIdentifier` looks up identifiers and dispatches PP handling. `Lex/TokenLexer.cpp:646–661,702–719,732ff` handles reinjection, paste and keyword kind resolution. `Lex/MacroArgs.cpp:157–205` runs argument pre-expansion by pushing a token stream and lexing; a token produced internally need not be passed to the parser. The real fixture reaches the parser via direct tokens, a header, alias/wrapper and paste. The pasted keyword need not have file-backed spelling. |
| Watcher and cache/lookahead | `Lex/Preprocessor.cpp:958–966` only notifies at outer lex level (or with `PreprocessToken`) and **never** for `IsReinjected`. `Lex/PPCaching.cpp:48–70` marks cache reads as reinjected and on a miss uses an inner `Lex`; `:105–113` fills lookahead with `Lex` after leaving caching mode. The caller/lex level and the original source of each cached token matter. GNU C has lookahead (e.g. statement label discrimination in `Parse/ParseStmt.cpp:195–201`) as well as recovery paths; seeing a token re-read is not proof it was notified before. The malformed statement control exercises label-discrimination lookahead and records a candidate; it does not count internal cache/re-read branches or prove their coverage. |
| Parser/Sema, including construction without retention | `Parse/ParseExpr.cpp:1341–1342,2850–2883` recognizes typed FILE/FILE_NAME keywords, requires a valid empty argument list, and dispatches `SourceLocIdentKind::File` / `FileName` to `Sema/SemaExpr.cpp:17537–17575`. A malformed call can give a token candidate without typed construction. `Parse/ParseDecl.cpp:223–232,598ff` parses GNU attribute arguments or stores late arguments where applicable; `Sema/SemaDeclAttr.cpp:2355–2365` materializes a constructor attribute from an integer priority, not the original expression. The isolated constructor case shows a candidate but no retained node. |
| Other supply routes | Review late GNU attribute token replay (`Parse/ParseCXXInlineMethods.cpp:726–762`), parser re-entry (`Parse/ParseDecl.cpp:5074,5377`), injected type-string parsing (`:8054–8094`), and alternate/imported AST sources separately. The C++ delayed paths are not GNU C17 fixture evidence. #42 fixes its frontend invocation, suppresses pragma handler dispatch and checks external sources; that does not account for every producer/consumer of token streams or prove global absence of imported or re-lexed tokens. No claim is made that each listed route is reachable with this profile. |
| Retained AST and names | The existing observer visits the retained AST only after an error-free parse. `AST/Expr.cpp:2248–2289` separately evaluates name expressions, using presumed names; PP helpers in `Lex/PPMacroExpansion.cpp:1966–1990` include path policy and basename handling. Neither the type nor retention proves evaluation, and value or presumed name cannot establish a token's physical origin. `#line` alone is not FILE use. |

The ordinary/restricted contrast checks the existing #37 golden (including
`sizeof`, an unselected `_Generic` association and a constant array bound),
an isolated folded attribute, PP FILE variants and macro argument discard,
inert `#line`/conditional/text/user-definition cases, and real PP/Sema errors.
Errors retain witnessed PP/token evidence without walking the recovered AST.
Tests check each channel at translation-unit scope; they neither join by
position or order nor use count equality as an exhaustiveness proof.

**Unproven:** no dominance proof ties every typed parser dispatch to a
watcher notification. In particular this audit does not close all first-lex,
lookahead/cache-miss, synthesized/injected and delayed-token paths in the
effective GNU C17 configuration. These are open coverage questions, not
assertions of a reachable clean missed FILE construction. A future proposal
could instrument the typed parser/Sema boundary for reference experiments
if needed; no hook, patch, synthetic recovery behavior or qualification
change is part of #48. No product target, cross-host name equivalence, or
time/CRT claim is inferred.
