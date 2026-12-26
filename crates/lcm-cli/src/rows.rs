//! The walk over the rows of a result, shared by the JSON and the CSV writers
//! (ADR-038): one producer per command, so the rows, their order and their values
//! are the same whatever the format.

/// Why a walk over the rows ended early.
pub(crate) enum Stop<E> {
    /// A snapshot could not be read (the message).
    Read(String),
    /// The consumer failed (a write failure).
    Visit(E),
}

impl<E> Stop<E> {
    pub(crate) fn read(err: impl std::fmt::Display) -> Self {
        Self::Read(err.to_string())
    }

    /// As a serializer's error; `visit` converts the consumer's own.
    pub(crate) fn serializer_error<S: serde::ser::Error>(self, visit: impl FnOnce(E) -> S) -> S {
        match self {
            Self::Read(message) => S::custom(message),
            Self::Visit(err) => visit(err),
        }
    }
}
