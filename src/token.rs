use std::fmt::Debug;
use std::hash::Hash;
use std::marker::PhantomData;

pub trait TokenMarker: Clone + PartialEq + Eq + Hash + Debug + Send + Sync + 'static {}

// impl<T: Clone + PartialEq + Eq + Hash + Debug + Send + Sync + 'static> TokenMarker for T {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair<Base: TokenMarker, Quote: TokenMarker> {
    _base: PhantomData<Base>,
    _quote: PhantomData<Quote>,
}

impl<Base: TokenMarker, Quote: TokenMarker> Pair<Base, Quote> {
    pub fn new() -> Self {
        Self {
            _base: PhantomData,
            _quote: PhantomData,
        }
    }
}

impl<Base: TokenMarker, Quote: TokenMarker> Default for Pair<Base, Quote> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::DefiError;

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    struct SOL;

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    struct USDC;

    impl TokenMarker for SOL {}
    impl TokenMarker for USDC {}
    #[test]
    fn pair_new_creates_pair() {
        let _pair = Pair::<SOL, USDC>::new();
    }

    #[test]
    fn pair_values_of_same_type_are_equal() {
        let a = Pair::<SOL, USDC>::new();
        let b = Pair::<SOL, USDC>::new();

        assert_eq!(a, b);
    }

    #[test]
    fn invalid_fee_error_formats_correctly() {
        let err = DefiError::InvalidFee(10_000);
        assert_eq!(err.to_string(), "invalid fee: 10000 bps (must be < 10000)");
    }

    #[test]
    fn insufficient_liquidity_error_formats_correctly() {
        let err = DefiError::InsufficientLiquidity {
            have: 100,
            need: 250,
        };

        assert_eq!(
            err.to_string(),
            "insufficient liquidity: have 100, need 250"
        );
    }

    #[test]
    fn slippage_exceeded_error_formats_correctly() {
        let err = DefiError::SlippageExceeded {
            got: 95,
            minimum: 100,
        };

        assert_eq!(
            err.to_string(),
            "slippage exceeded: received 95, minimum acceptable 100"
        );
    }

    #[test]
    fn invalid_tick_range_error_formats_correctly() {
        let err = DefiError::InvalidTickRange {
            lower: 10,
            upper: -10,
        };

        assert_eq!(
            err.to_string(),
            "invalid tick range: lower 10, upper -10"
        );
    }

    #[test]
    fn simple_errors_compare_equal() {
        assert_eq!(DefiError::MathOverflow, DefiError::MathOverflow);
        assert_eq!(DefiError::ZeroLiquidity, DefiError::ZeroLiquidity);
        assert_eq!(DefiError::InvalidAmount, DefiError::InvalidAmount);
    }

    #[test]
    fn parameterized_errors_compare_equal_when_fields_match() {
        let a = DefiError::InsufficientLiquidity {
            have: 10,
            need: 20,
        };
        let b = DefiError::InsufficientLiquidity {
            have: 10,
            need: 20,
        };

        assert_eq!(a, b);
    }

    #[test]
    fn parameterized_errors_compare_not_equal_when_fields_differ() {
        let a = DefiError::SlippageExceeded {
            got: 90,
            minimum: 100,
        };
        let b = DefiError::SlippageExceeded {
            got: 91,
            minimum: 100,
        };

        assert_ne!(a, b);
    }

    #[test]
    fn token_marker_trait_is_satisfied_for_dummy_tokens() {
        fn assert_token_marker<T: TokenMarker>() {}

        assert_token_marker::<SOL>();
        assert_token_marker::<USDC>();
    }
}