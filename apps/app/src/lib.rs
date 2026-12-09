//! The composition root of the product.
//!
//! [`run`] builds the adapters, gives them to the use cases and runs them.
//! `main.rs` only calls [`run`], so tests can run the whole product.

/// Builds the product and runs it until it finishes.
pub const fn run() {}

#[cfg(test)]
mod tests {
    use super::run;

    #[test]
    fn run_finishes() {
        run();
    }
}
