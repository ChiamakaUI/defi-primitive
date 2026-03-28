use crate::{
    error::{DefiError, DefiResult},
    orderbook::order::{Order, OrderSide, OrderType, Trade},
    token::{Pair, TokenMarker},
};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    marker::PhantomData,
};

pub struct OrderBook<Base: TokenMarker, Quote: TokenMarker> {
    bids: BTreeMap<u64, VecDeque<Order>>,
    asks: BTreeMap<u64, VecDeque<Order>>,
    index: HashMap<u64, (OrderSide, u64)>,
    pair: PhantomData<Pair<Base, Quote>>,
}

impl<Base: TokenMarker, Quote: TokenMarker> OrderBook<Base, Quote> {
    pub fn new() -> Self {
        Self {
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
            index: HashMap::new(),
            pair: PhantomData,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bids.is_empty() && self.asks.is_empty()
    }

    /// Best bid price (highest buy order price), or `None` if no bids.
    pub fn best_bid(&self) -> Option<u64> {
        self.bids.keys().next_back().copied()
    }

    /// Best ask price (lowest sell order price), or `None` if no ask
    pub fn best_ask(&self) -> Option<u64> {
        self.asks.keys().next().copied()
    }

    pub fn place_order(&mut self, mut incoming: Order) -> DefiResult<Vec<Trade>> {
        if incoming.quantity == 0 {
            return Err(DefiError::InvalidOrder);
        }
        // Validate market orders
        if matches!(incoming.order_type, OrderType::Market) && incoming.price.is_some() {
            return Err(DefiError::InvalidOrder);
        }

        if matches!(incoming.order_type, OrderType::Limit) && incoming.price.is_none() {
            return Err(DefiError::InvalidOrder);
        }

        let mut trades: Vec<Trade> = Vec::new();

        self.match_order(&mut incoming, &mut trades)?;

        if !incoming.is_completed() && matches!(incoming.order_type, OrderType::Limit) {
            let price = incoming.price.ok_or(DefiError::InvalidOrder)?;

            self.insert_resting_order(price, incoming);
        }

        Ok(trades)
    }

    fn insert_resting_order(&mut self, price: u64, order: Order) {
        self.index.insert(order.id, (order.side, price));
        match order.side {
            OrderSide::Ask => self.asks.entry(price).or_default().push_back(order),
            OrderSide::Bid => self.bids.entry(price).or_default().push_back(order),
        }
    }

    fn match_order(&mut self, incoming: &mut Order, trades: &mut Vec<Trade>) -> DefiResult<()> {
        while !incoming.is_completed() {
            let should_continue = match incoming.side {
                OrderSide::Bid => {
                    let best_price = self.best_ask();
                    Self::match_against_side(
                        incoming,
                        trades,
                        &mut self.asks,
                        &mut self.index,
                        best_price,
                        |order_price, book_price| order_price >= book_price,
                    )?
                }
                OrderSide::Ask => {
                    let best_price = self.best_bid();
                    Self::match_against_side(
                        incoming,
                        trades,
                        &mut self.bids,
                        &mut self.index,
                        best_price,
                        |order_price, book_price| order_price <= book_price,
                    )?
                }
            };

            if !should_continue {
                break;
            }
        }

        Ok(())
    }

    fn match_against_side<F>(
        incoming: &mut Order,
        trades: &mut Vec<Trade>,
        book_side: &mut BTreeMap<u64, VecDeque<Order>>,
        index: &mut HashMap<u64, (OrderSide, u64)>,
        best_price: Option<u64>,
        crosses: F,
    ) -> DefiResult<bool>
    where
        F: FnOnce(u64, u64) -> bool,
    {
        let best_price = match best_price {
            Some(price) => price,
            None => return Ok(false),
        };

        match incoming.order_type {
            OrderType::Market => {}
            OrderType::Limit => {
                let order_price = incoming.price.ok_or(DefiError::InvalidOrder)?;
                if !crosses(order_price, best_price) {
                    return Ok(false);
                }
            }
        }

        let remove_level = {
            let level = book_side
                .get_mut(&best_price)
                .ok_or(DefiError::OrderNotFound)?;
            Self::fill_against(incoming, level, trades, best_price, index)?;
            level.is_empty()
        };

        if remove_level {
            book_side.remove(&best_price);
        }

        Ok(true)
    }

    fn fill_against(
        incoming: &mut Order,
        level: &mut VecDeque<Order>,
        trades: &mut Vec<Trade>,
        price: u64,
        index: &mut HashMap<u64, (OrderSide, u64)>,
    ) -> DefiResult<()> {
        let maker = level.front_mut().ok_or(DefiError::OrderNotFound)?;
        let trade_qty = incoming.remaining().min(maker.remaining());

        maker.filled = maker.filled.saturating_add(trade_qty);
        incoming.filled = incoming.filled.saturating_add(trade_qty);

        let (bid_order_id, ask_order_id) = match incoming.side {
            OrderSide::Bid => (incoming.id, maker.id),
            OrderSide::Ask => (maker.id, incoming.id),
        };

        trades.push(Trade {
            bid_order_id,
            ask_order_id,
            price,
            quantity: trade_qty,
        });

        if maker.is_completed() {
            index.remove(&maker.id);
            level.pop_front();
        }

        Ok(())
    }

    pub fn cancel_order(&mut self, order_id: u64) -> DefiResult<Order> {
        let (side, price) = self
            .index
            .remove(&order_id)
            .ok_or(DefiError::OrderNotFound)?;

        let book_side = match side {
            OrderSide::Ask => &mut self.asks,
            OrderSide::Bid => &mut self.bids,
        };

        let queue = book_side.get_mut(&price).ok_or(DefiError::OrderNotFound)?;

        let pos = queue
            .iter()
            .position(|o| o.id == order_id)
            .ok_or(DefiError::OrderNotFound)?;

        let order = queue.remove(pos).ok_or(DefiError::OrderNotFound)?;

        if queue.is_empty() {
            book_side.remove(&price);
        }

        Ok(order)
    }

    /// Total resting liquidity on each side.
    pub fn total_liquidity(&self) -> (u128, u128) {
        let bid_liq = self
            .bids
            .values()
            .flat_map(|q| q.iter())
            .map(|o| o.remaining() as u128)
            .sum();
        let ask_liq = self
            .asks
            .values()
            .flat_map(|q| q.iter())
            .map(|o| o.remaining() as u128)
            .sum();
        (bid_liq, ask_liq)
    }
}

impl<Base: TokenMarker, Quote: TokenMarker> Default for OrderBook<Base, Quote> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::{
        error::DefiError,
        orderbook::order::{Order, OrderSide, OrderType, Trade},
    };

    // ── Token types ───────────────────────────────────────────────────────────

    #[derive(Debug, Clone, PartialEq, Eq, Hash)] struct BTC;
    #[derive(Debug, Clone, PartialEq, Eq, Hash)] struct USD;
    impl crate::token::TokenMarker for BTC {}
    impl crate::token::TokenMarker for USD {}

    // ── Helpers ───────────────────────────────────────────────────────────────

    fn book() -> OrderBook<BTC, USD> {
        OrderBook::new()
    }

    fn limit(id: u64, side: OrderSide, price: u64, qty: u64) -> Order {
        Order::new_limit(id, side, price, qty, id) // use id as timestamp for simplicity
    }

    fn market(id: u64, side: OrderSide, qty: u64) -> Order {
        Order::new_market(id, side, qty, id)
    }

    // ── Order validation ──────────────────────────────────────────────────────

    #[test]
    fn rejects_zero_quantity() {
        let mut b = book();
        let err = b.place_order(limit(1, OrderSide::Bid, 100, 0)).unwrap_err();
        assert_eq!(err, DefiError::InvalidOrder);
    }

    #[test]
    fn rejects_market_order_with_price() {
        let mut b = book();
        // Manually construct an invalid market order that has a price set
        let mut o = market(1, OrderSide::Bid, 10);
        o.price = Some(100);
        assert_eq!(b.place_order(o).unwrap_err(), DefiError::InvalidOrder);
    }

    #[test]
    fn rejects_limit_order_without_price() {
        let mut b = book();
        // Manually construct an invalid limit order with no price
        let mut o = limit(1, OrderSide::Bid, 100, 10);
        o.price = None;
        assert_eq!(b.place_order(o).unwrap_err(), DefiError::InvalidOrder);
    }

    // ── Empty book state ──────────────────────────────────────────────────────

    #[test]
    fn new_book_is_empty() {
        let b = book();
        assert!(b.is_empty());
        assert_eq!(b.best_bid(), None);
        assert_eq!(b.best_ask(), None);
        assert_eq!(b.total_liquidity(), (0, 0));
    }

    // ── Resting order placement ───────────────────────────────────────────────

    #[test]
    fn limit_bid_below_ask_rests_in_book() {
        let mut b = book();
        let trades = b.place_order(limit(1, OrderSide::Bid, 99, 10)).unwrap();
        assert!(trades.is_empty());
        assert_eq!(b.best_bid(), Some(99));
        assert!(!b.is_empty());
    }

    #[test]
    fn limit_ask_above_bid_rests_in_book() {
        let mut b = book();
        let trades = b.place_order(limit(1, OrderSide::Ask, 101, 10)).unwrap();
        assert!(trades.is_empty());
        assert_eq!(b.best_ask(), Some(101));
    }

    #[test]
    fn best_bid_is_highest_price() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Bid, 95, 5)).unwrap();
        b.place_order(limit(2, OrderSide::Bid, 99, 5)).unwrap();
        b.place_order(limit(3, OrderSide::Bid, 97, 5)).unwrap();
        assert_eq!(b.best_bid(), Some(99));
    }

    #[test]
    fn best_ask_is_lowest_price() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 105, 5)).unwrap();
        b.place_order(limit(2, OrderSide::Ask, 101, 5)).unwrap();
        b.place_order(limit(3, OrderSide::Ask, 103, 5)).unwrap();
        assert_eq!(b.best_ask(), Some(101));
    }

    // ── Book never crossed ────────────────────────────────────────────────────

    #[test]
    fn book_never_crossed_after_partial_match() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 5)).unwrap();
        b.place_order(limit(2, OrderSide::Bid, 100, 3)).unwrap(); // partial fill, 2 remain

        match (b.best_bid(), b.best_ask()) {
            (Some(bid), Some(ask)) => assert!(ask >= bid, "book crossed: bid={bid} ask={ask}"),
            _ => {} // one side empty is fine
        }
    }

    // ── Immediate full match ──────────────────────────────────────────────────

    #[test]
    fn full_match_produces_one_trade() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 10)).unwrap();
        let trades = b.place_order(limit(2, OrderSide::Bid, 100, 10)).unwrap();

        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].quantity, 10);
        assert_eq!(trades[0].price, 100);       // maker's price
        assert_eq!(trades[0].bid_order_id, 2);
        assert_eq!(trades[0].ask_order_id, 1);
    }

    #[test]
    fn full_match_empties_book() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 10)).unwrap();
        b.place_order(limit(2, OrderSide::Bid, 100, 10)).unwrap();
        assert!(b.is_empty());
    }

    // ── Partial fills ─────────────────────────────────────────────────────────

    #[test]
    fn incoming_larger_than_resting_partial_fill_remainder_rests() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 5)).unwrap();
        let trades = b.place_order(limit(2, OrderSide::Bid, 100, 10)).unwrap();

        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].quantity, 5);      // only 5 was available

        // 5 remaining on bid side
        assert_eq!(b.best_bid(), Some(100));
        assert_eq!(b.best_ask(), None);         // ask fully consumed
    }

    #[test]
    fn resting_larger_than_incoming_partial_fill_maker_stays() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 20)).unwrap();
        let trades = b.place_order(limit(2, OrderSide::Bid, 100, 5)).unwrap();

        assert_eq!(trades[0].quantity, 5);
        assert_eq!(b.best_ask(), Some(100)); // maker still resting with 15 remaining
        assert_eq!(b.best_bid(), None);
    }

    // ── Price-time priority ───────────────────────────────────────────────────

    #[test]
    fn earlier_order_at_same_price_matches_first() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 5)).unwrap(); // earlier
        b.place_order(limit(2, OrderSide::Ask, 100, 5)).unwrap(); // later

        let trades = b.place_order(limit(3, OrderSide::Bid, 100, 5)).unwrap();
        assert_eq!(trades[0].ask_order_id, 1); // earlier ask matched first
    }

    #[test]
    fn better_priced_ask_matches_before_worse() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 102, 5)).unwrap();
        b.place_order(limit(2, OrderSide::Ask, 100, 5)).unwrap(); // better price

        let trades = b.place_order(limit(3, OrderSide::Bid, 105, 5)).unwrap();
        assert_eq!(trades[0].ask_order_id, 2); // best ask (100) matched first
        assert_eq!(trades[0].price, 100);       // execution at maker's price
    }

    #[test]
    fn better_priced_bid_matches_before_worse() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Bid, 98, 5)).unwrap();
        b.place_order(limit(2, OrderSide::Bid, 100, 5)).unwrap(); // better price

        let trades = b.place_order(limit(3, OrderSide::Ask, 95, 5)).unwrap();
        assert_eq!(trades[0].bid_order_id, 2); // best bid (100) matched first
        assert_eq!(trades[0].price, 100);
    }

    // ── Sweep multiple levels ─────────────────────────────────────────────────

    #[test]
    fn incoming_bid_sweeps_multiple_ask_levels() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 3)).unwrap();
        b.place_order(limit(2, OrderSide::Ask, 101, 3)).unwrap();
        b.place_order(limit(3, OrderSide::Ask, 102, 3)).unwrap();

        let trades = b.place_order(limit(4, OrderSide::Bid, 102, 9)).unwrap();
        assert_eq!(trades.len(), 3);
        assert_eq!(trades.iter().map(|t| t.quantity).sum::<u64>(), 9);
        assert!(b.is_empty());
    }

    #[test]
    fn sweep_fills_at_each_makers_price() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 5)).unwrap();
        b.place_order(limit(2, OrderSide::Ask, 105, 5)).unwrap();

        let trades = b.place_order(limit(3, OrderSide::Bid, 110, 10)).unwrap();
        assert_eq!(trades[0].price, 100); // fills at maker's price, not taker's
        assert_eq!(trades[1].price, 105);
    }

    // ── Execution price ───────────────────────────────────────────────────────

    #[test]
    fn execution_always_at_maker_price_not_taker() {
        // Bid at 110, ask resting at 100. Should execute at 100, not 110.
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 10)).unwrap();
        let trades = b.place_order(limit(2, OrderSide::Bid, 110, 10)).unwrap();
        assert_eq!(trades[0].price, 100);
    }

    // ── No match when spread positive ─────────────────────────────────────────

    #[test]
    fn bid_below_ask_produces_no_trades() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 101, 10)).unwrap();
        let trades = b.place_order(limit(2, OrderSide::Bid, 99, 10)).unwrap();
        assert!(trades.is_empty());
        assert_eq!(b.best_bid(), Some(99));
        assert_eq!(b.best_ask(), Some(101));
    }

    // ── Market orders ─────────────────────────────────────────────────────────

    #[test]
    fn market_bid_matches_resting_ask() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 10)).unwrap();
        let trades = b.place_order(market(2, OrderSide::Bid, 10)).unwrap();
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].quantity, 10);
        assert_eq!(trades[0].price, 100); // market order fills at maker's price
    }

    #[test]
    fn market_ask_matches_resting_bid() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Bid, 100, 10)).unwrap();
        let trades = b.place_order(market(2, OrderSide::Ask, 10)).unwrap();
        assert_eq!(trades.len(), 1);
        assert_eq!(trades[0].quantity, 10);
    }

    #[test]
    fn market_order_does_not_rest_in_book() {
        // A market order with no opposing liquidity should not rest — it just goes unfilled.
        let mut b = book();
        let trades = b.place_order(market(1, OrderSide::Bid, 10)).unwrap();
        assert!(trades.is_empty());
        assert!(b.is_empty()); // market order NOT placed in book
    }

    #[test]
    fn market_order_sweeps_multiple_levels() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 3)).unwrap();
        b.place_order(limit(2, OrderSide::Ask, 101, 3)).unwrap();

        let trades = b.place_order(market(3, OrderSide::Bid, 6)).unwrap();
        assert_eq!(trades.len(), 2);
        assert_eq!(trades.iter().map(|t| t.quantity).sum::<u64>(), 6);
    }

    // ── Cancel order ─────────────────────────────────────────────────────────

    #[test]
    fn cancel_bid_removes_from_book() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Bid, 99, 10)).unwrap();
        let cancelled = b.cancel_order(1).unwrap();
        assert_eq!(cancelled.id, 1);
        assert!(b.is_empty());
    }

    #[test]
    fn cancel_ask_removes_from_book() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 101, 10)).unwrap();
        b.cancel_order(1).unwrap();
        assert!(b.is_empty());
    }

    #[test]
    fn cancel_nonexistent_order_returns_error() {
        let mut b = book();
        assert_eq!(b.cancel_order(999), Err(DefiError::OrderNotFound));
    }

    #[test]
    fn cancel_already_cancelled_returns_error() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Bid, 99, 10)).unwrap();
        b.cancel_order(1).unwrap();
        assert_eq!(b.cancel_order(1), Err(DefiError::OrderNotFound));
    }

    #[test]
    fn cancel_one_of_two_orders_at_same_price() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Bid, 100, 5)).unwrap();
        b.place_order(limit(2, OrderSide::Bid, 100, 5)).unwrap();

        b.cancel_order(1).unwrap();

        // Order 2 should still be there
        assert_eq!(b.best_bid(), Some(100));
        let (bid_liq, _) = b.total_liquidity();
        assert_eq!(bid_liq, 5); // only order 2 remains
    }

    // ── total_liquidity ───────────────────────────────────────────────────────

    #[test]
    fn total_liquidity_sums_all_resting_orders() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Bid, 99, 10)).unwrap();
        b.place_order(limit(2, OrderSide::Bid, 98, 20)).unwrap();
        b.place_order(limit(3, OrderSide::Ask, 101, 15)).unwrap();

        let (bids, asks) = b.total_liquidity();
        assert_eq!(bids, 30);
        assert_eq!(asks, 15);
    }

    #[test]
    fn total_liquidity_decreases_after_fill() {
        let mut b = book();
        b.place_order(limit(1, OrderSide::Ask, 100, 20)).unwrap();
        b.place_order(limit(2, OrderSide::Bid, 100, 5)).unwrap(); // partial fill

        let (_, asks) = b.total_liquidity();
        assert_eq!(asks, 15); // 20 - 5
    }

    // ── Trade fields ──────────────────────────────────────────────────────────

    #[test]
    fn trade_bid_ask_ids_are_correct_regardless_of_which_is_taker() {
        // Ask rests first (maker), bid is taker
        let mut b1 = book();
        b1.place_order(limit(1, OrderSide::Ask, 100, 10)).unwrap();
        let trades = b1.place_order(limit(2, OrderSide::Bid, 100, 10)).unwrap();
        assert_eq!(trades[0].bid_order_id, 2);
        assert_eq!(trades[0].ask_order_id, 1);

        // Bid rests first (maker), ask is taker
        let mut b2 = book();
        b2.place_order(limit(1, OrderSide::Bid, 100, 10)).unwrap();
        let trades = b2.place_order(limit(2, OrderSide::Ask, 100, 10)).unwrap();
        assert_eq!(trades[0].bid_order_id, 1);
        assert_eq!(trades[0].ask_order_id, 2);
    }

    // ── Order struct ─────────────────────────────────────────────────────────

    #[test]
    fn order_remaining_and_is_completed() {
        let mut o = limit(1, OrderSide::Bid, 100, 10);
        assert_eq!(o.remaining(), 10);
        assert!(!o.is_completed());
        o.filled = 10;
        assert_eq!(o.remaining(), 0);
        assert!(o.is_completed());
    }

    #[test]
    fn order_remaining_does_not_underflow() {
        let mut o = limit(1, OrderSide::Bid, 100, 5);
        o.filled = 99; // more than quantity — saturating_sub
        assert_eq!(o.remaining(), 0);
    }
}
