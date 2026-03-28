use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DefiError {
    #[error("math overflow")]
    MathOverflow,

    #[error("division by zero")]
    DivisionByZero,

    // #[error("insufficient liquidity")]
    // InsufficientLiquidity,

    // #[error("zero amount in")]
    // ZeroAmountIn,

    #[error("zero liquidity in pool")]
    ZeroLiquidity,

    #[error("insufficient liquidity: have {have}, need {need}")]
    InsufficientLiquidity { have: u128, need: u128 },

    #[error("invalid amount")]
    InvalidAmount,

    #[error("invalid reserves")]
    InvalidReserves,

    #[error("price out of range")]
    PriceOutOfRange,

    #[error("position not found")]
    PositionNotFound,

    #[error("order not found")]
    OrderNotFound,

    // #[error("order is fully filled")]
    // OrderFullyFilled,

    #[error("invalid order")]
    InvalidOrder,

    #[error("invalid tick range: lower {lower}, upper {upper}")]
    InvalidTickRange {lower: i32, upper: i32},

    // #[error("book side empty")]
    // EmptyBookSide,

    // #[error("Slippage tolerance exceeded")]
    // SlippageExceeded,

    #[error("slippage exceeded: received {got}, minimum acceptable {minimum}")]
    SlippageExceeded { got: u128, minimum: u128 },

    // #[error("Invalid price range for concentrated liquidity")]
    // InvalidPriceRange,

    #[error("invalid fee: {0} bps (must be < 10000)")]
    InvalidFee(u32),

    #[error("Tick not found")]
    TickNotFound,
}

pub type DefiResult<T> = Result<T, DefiError>;