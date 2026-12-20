# Frozen private replay pair

Verbatim #43 fixture exports from `LCM_INTERNAL_REPLAY_FIXTURES` (LLVM 18.1.8),
`clean` and `not-run`. Both requests contain the same CRLF main. Only the
explicit target changes. The clean result reports one S/E pair and D=0; the
unsupported target never started a frontend and reports no E or pair and D=null.
The Rust test injects the saved responses into the existing private exchange,
then compares their common facts with a fresh source-only v3 result. It neither
runs these profile requests nor re-establishes their native correspondence or
public eligibility. These are private regression inputs, not output examples
for a public schema.
