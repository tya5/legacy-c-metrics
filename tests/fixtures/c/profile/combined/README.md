# Same-session fixed-epoch complexity and replay evidence (#32)

The test mounts `date_header.h` under the virtual filename `Jan  2 2000`.
The fixed epoch makes `__has_include(__DATE__)` true, and the actual include
supplies `STEP`. From ADR-001/002/004, the selected definition has S=1
(written function base), E=2 (source base plus one macro-body `if`), D=+1.
The other same-named source row has S=2 (base and written `while`) and no pair.
