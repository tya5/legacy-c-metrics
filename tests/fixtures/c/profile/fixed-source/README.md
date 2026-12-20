# Fixed-main source-only acceptance

The fixture has 11 physical lines. Under ADR-001/004, `kept` has S=2
(baseline plus `if`), function LOC=4 and physical range [3,1] to [6,1]. Its
written `#if` contributes [2,1] to the stable function ID and contributes one
branch at depth one to the file's P=2. `uncertain` has function LOC=4 and
range [8,1] to [11,1]; its unsupported `__extension__` leaves S unknown
with the source diagnostic, not zero (ADR-006). Neither metric depends on an
active configuration. The test copies these bytes along with a manifest
listing only `src/leaf.h`, which is deliberately absent. The accepted v3
continuation adds only the `listed_dependency_missing` diagnostic; it must
preserve the complete source-only file record and the original diagnostic.
