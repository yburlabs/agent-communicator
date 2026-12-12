//! The domain and use cases of the `dexter` module.
//!
//! This crate has no I/O. It gets files, network, time and the environment
//! through traits that `dexter-adapters` implements.

// A pure crate never needs unsafe code, so no #[expect] can let it in.
#![forbid(unsafe_code)]

use dexter_contract::{Decision, ModelError, Point};

/// What the worker answered: an error text, a click as numbers, or `done`.
///
/// An error wins. A click must hold two numbers that fit a point. `done` counts only when it is true.
///
/// # Errors
///
/// Gives `Failed` for an error text, a bad click or an answer with no decision.
pub fn decision(
    error: Option<&str>,
    click: Option<&[Option<i64>]>,
    done: Option<bool>,
) -> Result<Decision, ModelError> {
    if let Some(error) = error {
        return Err(ModelError::Failed(error.to_owned()));
    }
    if let Some(click) = click {
        let mut numbers = click.iter().map(|n| n.and_then(|n| i32::try_from(n).ok()));
        if let (Some(Some(x)), Some(Some(y)), None) =
            (numbers.next(), numbers.next(), numbers.next())
        {
            return Ok(Decision::Click(Point { x, y }));
        }
        return Err(ModelError::Failed("a click needs two numbers".to_owned()));
    }
    if done == Some(true) {
        return Ok(Decision::Done);
    }
    Err(ModelError::Failed("the worker gave no decision".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_needs_two_numbers_that_fit() {
        assert_eq!(
            decision(None, Some(&[Some(5), Some(7)]), None),
            Ok(Decision::Click(Point { x: 5, y: 7 }))
        );
        for bad in [
            vec![Some(1)],
            vec![Some(1), Some(2), Some(3)],
            vec![Some(1), None],
            vec![Some(1), Some(i64::MAX)],
        ] {
            assert!(decision(None, Some(&bad), None).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn done_counts_only_when_true_and_an_error_wins() {
        assert_eq!(decision(None, None, Some(true)), Ok(Decision::Done));
        decision(None, None, Some(false)).unwrap_err();
        decision(None, None, None).unwrap_err();
        assert_eq!(
            decision(Some("boom"), Some(&[Some(1), Some(2)]), Some(true)),
            Err(ModelError::Failed("boom".to_owned()))
        );
    }
}
