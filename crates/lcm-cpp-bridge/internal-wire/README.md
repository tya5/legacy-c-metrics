# Private profile replay wire (#43)

These Draft 2020-12 schemas describe **internal C ABI transfer**, not a public
snapshot, CLI feature, or stable external contract. `lcm_analyze_file` request
v4 `profile_replay` returns result v7. ABI v1, its three exports and ownership
are unchanged. Request v2/v3 still returns v6; the legacy readers and schemas
are separate. A legacy engine's v4 error is not retried with another version
or a real file path.

## Request boundary beyond JSON Schema

- The raw request is strict JSON and UTF-8. The version is the literal integer
  `4`, not `4.0`, `4e0`, `+4` or a string. JSON Schema validates the decoded
  value, not this lexical distinction.
- No object may repeat any member name, even after JSON escape decoding (for
  example, `main` and `m\u0061in`). Unpaired UTF-16 surrogate escapes are
  rejected; paired escapes decode normally. Embedded decoded NUL is rejected
  in all strings. The ABI argument itself is a NUL-terminated C string, not a
  length-delimited buffer.
- At most 4,096 `profile.files` rows and 33,554,432 bytes (32 MiB) of **total
  decoded UTF-8 file content** are allowed, including main. Both limits are
  inclusive. This is not a count of JSON bytes, characters, UTF-16 code units,
  or each individual file's bytes. Empty content is valid. No normalization
  of line endings, BOM, or trailing bytes is performed.
- `main` is exactly one relative virtual path in `profile.files`, with the
  same decoded key and no second copy of its content. The boundary enforces
  the existing typed `/project` profile, path rules and unique file keys;
  these are not requests to consult the host FS. Target is explicit; an
  unsupported explicit triple is a typed initialization failure without host
  default. Bad request shape/spelling is an ABI request error, not a v7 record.

## Result and consumer checks

`values` has exactly `LOC`, `BLOC`, `CLOC`, `SLOC` (S), then `PP_BRANCH_COUNT`,
`PP_ELIF_COUNT`, `PP_DEPTH`, `P_COMPLEXITY` (P). The tuple is fixed even when a
measurement is unknown or the frontend did not run. `functions` are indexed
from those same main bytes. Pair indices, nonempty E observations, independent
D gates and D arithmetic are checked by the v7 consumer, not inferred from
row order or validated by JSON Schema alone. A numeric zero D is not `null`.

The combined producer installs the watcher before frontend parsing. A
`not_run` record requires the frontend, watcher and retained-walk gaps and
cannot contain a callback or watched-token observation. For `ended_with_error`
callback and watched-token prefixes can survive, but the retained AST is not
walked. Only `ended_without_error` attempts that walk, which may be interrupted.
The absence of a gap or of an observation does not prove a capability. Every
v7 record retains `capability_audit_missing`; there is no eligible state.

## Regenerating and checking

The Cargo test `private_schemas_match_types_and_native_wire_fixtures` compares
these files to schemas derived from the v4 serializer and v7 consumer, and
runs paired real ABI fixtures for clean, unknown target, PP error and Sema
error cases. Set `LCM_UPDATE_SCHEMA=1` for that test only to regenerate the two
private files. Set `LCM_INTERNAL_REPLAY_FIXTURES` to an empty working directory
to also write the actual request and response bytes. For an independent Draft
2020-12 compatibility check, pass each emitted `*.v4.json` to a validator with
`request-v4.schema.json` and each `*.v7.json` with `result-v7.schema.json`; for
example, using the Python `jsonschema` package:

```sh
for fixture in "$LCM_INTERNAL_REPLAY_FIXTURES"/*.v4.json; do
  python -m jsonschema -i "$fixture" crates/lcm-cpp-bridge/internal-wire/request-v4.schema.json
done
for fixture in "$LCM_INTERNAL_REPLAY_FIXTURES"/*.v7.json; do
  python -m jsonschema -i "$fixture" crates/lcm-cpp-bridge/internal-wire/result-v7.schema.json
done
```
