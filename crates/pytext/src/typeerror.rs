//! The texts of the `TypeError`s CPython raises for an operation a type
//! does not support, as the pinned CPython words them.

/// `item in value` for a `value` of type `class` that is neither a
/// container nor iterable (`_PySequence_IterSearch`; CPython 3.13 said
/// only "is not iterable").
pub fn not_a_container(class: &str) -> String {
    format!("argument of type '{class}' is not a container or iterable")
}

#[cfg(test)]
mod tests;
