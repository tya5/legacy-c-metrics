# Active pragma starts (#35, LLVM 18.1.8)

The two includes of `h.h` keep their existing lookup events; Clang enters
`once.h` (mounted as `h.h`) only once, or the struct would be redefined.
Clang searches for the dependency in both introducer forms without an
include/probe event and without entering the dependency. The pragma start
observations do not identify handlers, their effects, or dependency lookups.
The inactive/uninvoked/dropped sites and string literal are not observations.
The pasted operator has a physical expansion but no file-backed spelling.
An appended missing dependency, in either introducer form, diagnoses a PP
error after the active prefix; a malformed `_Pragma(1)` diagnoses before emitting a pragma start.
