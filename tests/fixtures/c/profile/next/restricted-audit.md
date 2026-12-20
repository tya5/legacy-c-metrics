# Restricted include evidence (#45)

Scope: the #42 internal `runRestrictedProfile` trial, GNU C17 and Clang
`llvmorg-18.1.8` (`find_package(Clang 18.1.8 EXACT)`). This is a source-path
review and fixture rationale, not an allowlist or a capability verdict. The
three counters record reached notifications only. The ordinary opt-in lookup
form for `#import` remains `Unknown`, as does the form of **each** `HasInclude`
result. This trial does not control a directive or a builtin and does not
change #38's `CapabilityAuditMissing` or #43's producer.

## Branches before and after notification

| Path in Clang 18.1.8 | What can be shown, and what cannot |
| --- | --- |
| `Lex/PPDirectives.cpp:1237–1267,1927–1959,2615–2652` | Active `pp_include`, `pp_include_next`, `pp_import` are dispatched separately. Next in the primary C file can warn and fall back to an ordinary starting point; the typed directive is still next. Header next uses the current search context, not a result inferred from its filename. GNU C `#import` calls the common handler; the distinct MS compatibility import is outside the trial and MSVC compatibility is checked off. Non-selected text does not enter active dispatch. |
| `PPDirectives.cpp:1967–1989,2144–2163` | Header operand lex/validation can fail before `InclusionDirective`. Macro expansion may already have happened. A broken operand can therefore produce a frontend error with zero directive notifications; no start, lookup, or branch coverage is inferred. |
| `PPDirectives.cpp:2017–2129,2358–2411` | A missing valid header can produce a diagnostic and still notify with no resolved file. Include-guard and import-once skip still notify. `EnterOnce` is passed to `ShouldEnterIncludeFile` **before** notification; an import notification is not an entry event. Extra angled-to-quoted/typo recovery lookups are not individually reported; typo recovery can also change the reported name. Do not treat the final row as an audit of all attempted paths. |
| `PPDirectives.cpp:1103–1119,2221–2280,2280–2341,2386–2407` | The through-header path can return before notification; preamble recording can also return before it. The restricted trial checks the PCH/preamble inputs and effective through-header mode. Single-file parse mode is checked off; include-depth limit/recovery remains frontend behavior, not a success/absence assertion. Header-unit/module translation has pre-notification returns; the typed trial checks the configuration for C++/ObjC, modules, module maps/prebuilt inputs, API Notes and external sources. These checks do not themselves prove no later dynamic load. |
| `Lex/Preprocessor.cpp:843–860,884–936,1195–1204`; `Lex/Pragma.cpp:167–183` | A module import declaration is distinct from textual `#import`; an invalid hash location marks that declaration branch, which does not emit `InclusionDirective`. Clang's contextual import checks `Modules || DebuggerSupport`, so both are checked off; the standard C++ tracker has its own `CPlusPlusModules` gate. #42 already disables pragma handler dispatch and records pragma start; it is not an observer of handler identity or effects. |
| `Frontend/InitPreprocessor.cpp:1448–1472`; `PPDirectives.cpp:2655–2675`; `Basic/SourceManager.cpp:1439–1446` | `-imacros` would synthesize `#__include_macros` in predefines. #42 uses the generated predefines buffer without macro-includes/forced includes or remapped buffers. The pseudo-directive tests the actual buffer identifier, not the presumed filename; the fixture checks that `#line "<built-in>"` in a VFS file does not reach that route. |
| `Lex/PPMacroExpansion.cpp:488–494,1212–1282,1795–1809`; `Lex/PPLexerChange.cpp:162` | `MacroExpands` occurs before the actual builtin dispatch; require the builtin macro definition and identifier. A malformed operand can yield that notification without a `HasInclude` result. Macro token entry can clear `CurDirLookup`; the same builtin operator does not fix search origin. Neither callback order nor coordinates link the two kinds of observation. |

The tests compare ordinary and restricted runs. The two-root golden exercises
header next, direct probes, macro operand and a macro-produced builtin, and
negative/inactive cases. Additional contrasts use a warning-only primary next,
a guard-skipped second attempt, and two ordinary inclusions versus two import
notifications with just one entry. Missing and malformed operands distinguish
frontend failure, attempted lookup notification, and unobserved start. These
are fixture facts, not exhaustiveness evidence. A branch with effects not
covered by the audited settings and available notifications remains
**unproven**. No wider audit of loader, CRT, FILE, or all lookup APIs is claimed;
no LLVM patch, extra parse, or new entry control is used. Extending coverage
would require a separate decision, not a guess from an empty trace.
