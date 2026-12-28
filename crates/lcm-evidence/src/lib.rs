//! External evidence readers (ADR-011, ADR-074). The first is the compiler's stack
//! usage: the `.su` files that GCC and Clang write for `-fstack-usage`.

mod su;

pub use su::{Frame, StackKind, StackReading, SuError, parse, pick_function, reading, su_files};
