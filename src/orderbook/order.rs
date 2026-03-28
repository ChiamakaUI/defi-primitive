#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrderSide {
    /// Buy order — wants to acquire the base token.
    Bid,
    /// Sell order — wants to sell the base token.
    Ask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderType {
    Limit,
    Market,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub id: u64,
    pub side: OrderSide,
    pub order_type: OrderType,
    pub price: Option<u64>,
    pub quantity: u64,
    pub filled: u64,
    pub timestamp: u64,
}

impl Order {
    pub fn new_limit(id: u64, side: OrderSide, price: u64, quantity: u64, timestamp: u64) -> Self {
        Self {
            id,
            side,
            order_type: OrderType::Limit,
            price: Some(price),
            quantity,
            filled: 0,
            timestamp,
        }
    }

    pub fn new_market(id: u64, side: OrderSide, quantity: u64, timestamp: u64) -> Self {
        Self {
            id,
            side,
            order_type: OrderType::Market,
            price: None,
            quantity,
            filled: 0,
            timestamp,
        }
    }

    pub fn remaining(&self) -> u64 {
        self.quantity.saturating_sub(self.filled)
    }

    pub fn is_completed(&self) -> bool {
        self.remaining() == 0
    }
}

/// A completed trade between a resting maker and an incoming taker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trade {
    /// Order ID of the buyer side.
    pub bid_order_id: u64,
    /// Order ID of the seller side.
    pub ask_order_id: u64,
    /// Execution price (the resting maker's limit price).
    pub price: u64,
    /// Base token quantity exchanged.
    pub quantity: u64,
}