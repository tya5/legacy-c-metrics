# `clang_record_layout` (ADR-080)

Hand-derived from the C rules and the two targets' ABIs, not taken from a run. A layout is
`size/alignment` in bytes, then each FieldDecl as `name@offset:size` in bits (`-` for one without a
name, `b` after the size of a bit-field). Every profile names its `--target`, so the rules do
not depend on the host (a Windows target lays bit-fields out differently).

- `p64`: `--target=x86_64-unknown-linux-gnu`; `layout.c`, `pack_a.c`, `pack_b.c`, `bad.c`.
- `p32`: `--target=i686-unknown-linux-gnu`; `layout.c` only.

## `layout.c`

| record | `p64` | `p32` | why |
|---|---|---|---|
| `padded` | 12/4 c@0:8 i@32:32 d@64:8 | same | `i` is aligned to 4, 3 bytes of padding at the end |
| `words` | 32/8 c@0:8 l@64:64 p@128:64 d@192:64 | 20/4 c@0:8 l@32:32 p@64:32 d@96:64 | `long` and pointers are 8 or 4 bytes; the i386 ABI aligns a `double` member to 4 |
| `packed` | 5/1 c@0:8 i@8:32 | same | no padding, alignment 1 |
| `aligned_to` | 16/16 c@0:8 | same | the size is a multiple of the alignment |
| `pragma_pack` | 6/2 c@0:8 i@16:32 | same | `i` is aligned to at most 2 |
| `bits` | 12/4 a@0:3b -@3:5b b@8:4b -@32:0b c@32:9b plain@64:32 | same | `unsigned : 0` starts the next unit of 32 bits; 41 bits are used, so `plain` is at 64 |
| `outer` | 20/4 tag@0:8 -@32:64 u@96:64 | same | the anonymous struct is one member without a name; its members are its own |
| the anonymous struct | 8/4 x@0:16 y@32:32 | same | offsets from its own start |
| the union `u` | 8/4 i@0:32 b@0:48 | same | every member at 0; 6 bytes rounded up to 8 |
| `flexible` | 4/4 n@0:32 tail@32:0 | same | a flexible array member has size 0 |
| `empty` | 0/1, no members | same | GNU C: size 0; an empty list, not null |
| `gone` | `not_applicable` | `not_applicable` | its arm is skipped |

## Headers and the other files (`p64`)

| file | record | layout | why |
|---|---|---|---|
| `common.h` | `common` | 8/4 c@0:8 i@32:32 | `pack_a.c` and `pack_b.c` give the same |
| `shared.h` | `shared` | `translation_unit_dependent` | 5/1 after `#pragma pack(1)` in `pack_a.c`, 8/4 in `pack_b.c`; its `TYPE_MEMBER_COUNT` is 2 in both and stays available |
| `pack_b.c` | `holds` | 12/4 c@0:8 s@32:64 | the unit's own `shared` is 8/4 |
| `bad.c` | `lost` | `missing_header` | `absent.h` is not found, so the unit has no E |

In `p32` no unit is or reads these files: `missing_build_profile`.
