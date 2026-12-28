//! External evidence readers (ADR-011, ADR-074, ADR-076). The compiler's stack usage:
//! the `.su` files that GCC and Clang write for `-fstack-usage`. External tools'
//! findings: SARIF 2.1.0 logs.

mod sarif;
mod su;

pub use sarif::{
    ColumnKind, Item, Level, Lines, Place, PlacePath, Run, SarifError, byte_column, parse_sarif,
    sarif_files,
};
pub use su::{Frame, StackKind, StackReading, SuError, parse, pick_function, reading, su_files};
