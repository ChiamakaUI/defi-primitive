use defi_primitive::{
    amm::{
        concentrated_liquidity::{
            ConcentratedLiquidityPool, Position, TickRange, SCALE,
        },
        constant_product::ConstantProductPool,
    },
    orderbook::{engine::OrderBook, order::{Order, OrderSide}},
    token::TokenMarker,
};

use proptest::prelude::*;

// ── Token types ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Hash)] struct TKA;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] struct TKB;
impl TokenMarker for TKA {}
impl TokenMarker for TKB {}

// ═════════════════════════════════════════════════════════════════════════════
// Constant Product AMM
// ═════════════════════════════════════════════════════════════════════════════

proptest! {
    /// k must never decrease after any swap (fees captured in reserves).
    #[test]
    fn prop_cp_k_never_decreases_after_swap(
        rx    in 1_000u128..1_000_000u128,
        ry    in 1_000u128..1_000_000u128,
        swap  in 1u128..10_000u128,
        fee   in 0u32..500u32,
    ) {
        let mut pool = ConstantProductPool::<TKA, TKB>::new(fee).unwrap();
        pool.add_liquidity(rx, ry).unwrap();
        let k0 = pool.invariant().unwrap();
        let _ = pool.swap_x_for_y(swap, 0);
        let k1 = pool.invariant().unwrap();
        prop_assert!(k1 >= k0, "k decreased: before={k0} after={k1}");
    }

    /// Swap output is always strictly less than the full opposing reserve.
    #[test]
    fn prop_cp_swap_never_drains_reserve(
        rx   in 1_000u128..1_000_000u128,
        ry   in 1_000u128..1_000_000u128,
        swap in 1u128..500_000u128,
    ) {
        let mut pool = ConstantProductPool::<TKA, TKB>::new(30).unwrap();
        pool.add_liquidity(rx, ry).unwrap();
        let ry_before = pool.reserve_y;
        if let Ok(out) = pool.swap_x_for_y(swap, 0) {
            prop_assert!(out < ry_before, "out={out} >= reserve_y={ry_before}");
            prop_assert!(pool.reserve_x > 0);
            prop_assert!(pool.reserve_y > 0);
        }
    }

    /// quote_x_for_y must exactly match actual swap output.
    #[test]
    fn prop_cp_quote_matches_swap(
        rx   in 10_000u128..1_000_000u128,
        ry   in 10_000u128..1_000_000u128,
        swap in 1u128..1_000u128,
    ) {
        let mut pool = ConstantProductPool::<TKA, TKB>::new(30).unwrap();
        pool.add_liquidity(rx, ry).unwrap();
        let quoted = pool.quote_x_for_y(swap).unwrap();
        let actual = pool.swap_x_for_y(swap, 0).unwrap();
        prop_assert_eq!(quoted, actual);
    }

    /// Add then remove liquidity returns at most what was deposited.
    #[test]
    fn prop_cp_remove_lte_deposited(
        x in 1_000u128..1_000_000u128,
        y in 1_000u128..1_000_000u128,
    ) {
        let mut pool = ConstantProductPool::<TKA, TKB>::new(0).unwrap();
        let shares = pool.add_liquidity(x, y).unwrap();
        let (rx, ry) = pool.remove_liquidity(shares).unwrap();
        prop_assert!(rx <= x, "rx={rx} > deposited_x={x}");
        prop_assert!(ry <= y, "ry={ry} > deposited_y={y}");
    }

    /// Zero-fee output matches analytic formula: out = ry*in / (rx + in).
    #[test]
    fn prop_cp_zero_fee_matches_formula(
        rx  in 1_000u128..100_000u128,
        ry  in 1_000u128..100_000u128,
        amt in 1u128..500u128,
    ) {
        let mut pool = ConstantProductPool::<TKA, TKB>::new(0).unwrap();
        pool.add_liquidity(rx, ry).unwrap();
        let arx = pool.reserve_x;
        let ary = pool.reserve_y;
        let expected = ary * amt / (arx + amt);
        let actual = pool.swap_x_for_y(amt, 0).unwrap();
        prop_assert_eq!(actual, expected);
    }

    /// Higher fee always yields less or equal output for same input.
    #[test]
    fn prop_cp_higher_fee_lte_output(
        rx      in 100_000u128..1_000_000u128,
        ry      in 100_000u128..1_000_000u128,
        swap    in 1_000u128..10_000u128,
        fee_lo  in 0u32..50u32,
        fee_hi  in 51u32..500u32,
    ) {
        let mut pool_lo = ConstantProductPool::<TKA, TKB>::new(fee_lo).unwrap();
        let mut pool_hi = ConstantProductPool::<TKA, TKB>::new(fee_hi).unwrap();
        pool_lo.add_liquidity(rx, ry).unwrap();
        pool_hi.add_liquidity(rx, ry).unwrap();
        let out_lo = pool_lo.quote_x_for_y(swap).unwrap();
        let out_hi = pool_hi.quote_x_for_y(swap).unwrap();
        prop_assert!(out_lo >= out_hi,
            "lower fee={fee_lo} gave less output ({out_lo}) than fee={fee_hi} ({out_hi})");
    }

    /// Swap never errors after valid liquidity is added.
    #[test]
    fn prop_cp_swap_always_succeeds_with_liquidity(
        rx   in 10_000u128..1_000_000u128,
        ry   in 10_000u128..1_000_000u128,
        swap in 1u128..1_000u128,
    ) {
        let mut pool = ConstantProductPool::<TKA, TKB>::new(30).unwrap();
        pool.add_liquidity(rx, ry).unwrap();
        let result = pool.swap_x_for_y(swap, 0);
        prop_assert!(result.is_ok(), "unexpected error: {:?}", result);
    }

    /// Slippage guard rejects when min_out exceeds quoted output.
    #[test]
    fn prop_cp_slippage_guard_rejects_above_quote(
        rx   in 10_000u128..1_000_000u128,
        ry   in 10_000u128..1_000_000u128,
        swap in 1u128..1_000u128,
    ) {
        let mut pool = ConstantProductPool::<TKA, TKB>::new(30).unwrap();
        pool.add_liquidity(rx, ry).unwrap();
        let quoted = pool.quote_x_for_y(swap).unwrap();
        // Demanding 1 more than possible must fail
        let result = pool.swap_x_for_y(swap, quoted + 1);
        prop_assert!(result.is_err(), "expected slippage error");
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// Concentrated Liquidity Pool
// ═════════════════════════════════════════════════════════════════════════════

fn make_cl_pool(fee: u32) -> ConcentratedLiquidityPool<TKA, TKB> {
    ConcentratedLiquidityPool::new(SCALE, 0, fee).unwrap()
}

fn make_position(lower: i32, upper: i32, liquidity: u128) -> Position {
    Position {
        range: TickRange::new(lower, upper).unwrap(),
        owner: "proptest".to_string(),
        liquidity,
    }
}

proptest! {
    /// X→Y swap always decreases sqrt_price.
    #[test]
    fn prop_cl_x_for_y_decreases_price(
        liquidity in 10_000u128..1_000_000u128,
        amount_in in 1u128..200u128,
    ) {
        let mut pool = make_cl_pool(30);
        pool.add_position(1, make_position(-500, 500, liquidity)).unwrap();
        let sp_before = pool.sqrt_price;
        if let Ok(_) = pool.swap_x_for_y(amount_in) {
            prop_assert!(pool.sqrt_price <= sp_before,
                "X→Y should not increase sqrt_price: before={sp_before} after={}", pool.sqrt_price);
        }
    }

    /// Y→X swap always increases sqrt_price.
    #[test]
    fn prop_cl_y_for_x_increases_price(
        liquidity in 10_000u128..1_000_000u128,
        amount_in in 1u128..200u128,
    ) {
        let mut pool = make_cl_pool(30);
        pool.add_position(1, make_position(-500, 500, liquidity)).unwrap();
        let sp_before = pool.sqrt_price;
        if let Ok(_) = pool.swap_y_for_x(amount_in) {
            prop_assert!(pool.sqrt_price >= sp_before,
                "Y→X should not decrease sqrt_price: before={sp_before} after={}", pool.sqrt_price);
        }
    }

    /// quote_x_for_y must exactly match swap_x_for_y output.
    #[test]
    fn prop_cl_quote_matches_swap_x_for_y(
        liquidity in 50_000u128..500_000u128,
        amount_in in 1u128..100u128,
    ) {
        let mut pool = make_cl_pool(30);
        pool.add_position(1, make_position(-500, 500, liquidity)).unwrap();
        if let Ok(quoted) = pool.quote_x_for_y(amount_in) {
            let mut pool2 = make_cl_pool(30);
            pool2.add_position(1, make_position(-500, 500, liquidity)).unwrap();
            let actual = pool2.swap_x_for_y(amount_in).unwrap();
            prop_assert_eq!(quoted.amount_out, actual.amount_out);
            prop_assert_eq!(quoted.total_fee,  actual.total_fee);
        }
    }

    /// quote_y_for_x must exactly match swap_y_for_x output.
    #[test]
    fn prop_cl_quote_matches_swap_y_for_x(
        liquidity in 50_000u128..500_000u128,
        amount_in in 1u128..100u128,
    ) {
        let mut pool = make_cl_pool(30);
        pool.add_position(1, make_position(-500, 500, liquidity)).unwrap();
        if let Ok(quoted) = pool.quote_y_for_x(amount_in) {
            let mut pool2 = make_cl_pool(30);
            pool2.add_position(1, make_position(-500, 500, liquidity)).unwrap();
            let actual = pool2.swap_y_for_x(amount_in).unwrap();
            prop_assert_eq!(quoted.amount_out, actual.amount_out);
            prop_assert_eq!(quoted.total_fee,  actual.total_fee);
        }
    }

    /// Step fees sum to total_fee in every swap.
    #[test]
    fn prop_cl_step_fees_sum_to_total(
        liquidity in 10_000u128..500_000u128,
        amount_in in 1u128..200u128,
    ) {
        let mut pool = make_cl_pool(30);
        pool.add_position(1, make_position(-500, 500, liquidity)).unwrap();
        if let Ok(outcome) = pool.swap_x_for_y(amount_in) {
            let step_sum: u128 = outcome.steps.iter().map(|s| s.fee_charged).sum();
            prop_assert_eq!(step_sum, outcome.total_fee);
        }
    }

    /// Total consumed across steps never exceeds amount_in.
    #[test]
    fn prop_cl_consumed_never_exceeds_input(
        liquidity in 10_000u128..500_000u128,
        amount_in in 1u128..200u128,
    ) {
        let mut pool = make_cl_pool(30);
        pool.add_position(1, make_position(-500, 500, liquidity)).unwrap();
        if let Ok(outcome) = pool.swap_x_for_y(amount_in) {
            let consumed: u128 = outcome.steps.iter().map(|s| s.amount_in_consumed).sum();
            prop_assert!(consumed <= amount_in,
                "consumed={consumed} > amount_in={amount_in}");
        }
    }

    /// quote never mutates pool state.
    #[test]
    fn prop_cl_quote_does_not_mutate(
        liquidity in 10_000u128..500_000u128,
        amount_in in 1u128..200u128,
    ) {
        let mut pool = make_cl_pool(30);
        pool.add_position(1, make_position(-500, 500, liquidity)).unwrap();
        let tick_before = pool.current_tick;
        let sp_before   = pool.sqrt_price;
        let liq_before  = pool.liquidity;
        let _ = pool.quote_x_for_y(amount_in);
        prop_assert_eq!(pool.current_tick, tick_before);
        prop_assert_eq!(pool.sqrt_price,   sp_before);
        prop_assert_eq!(pool.liquidity,    liq_before);
    }

    /// swap mutates state to exactly match the returned outcome.
    #[test]
    fn prop_cl_swap_state_matches_outcome(
        liquidity in 10_000u128..500_000u128,
        amount_in in 1u128..200u128,
    ) {
        let mut pool = make_cl_pool(30);
        pool.add_position(1, make_position(-500, 500, liquidity)).unwrap();
        if let Ok(outcome) = pool.swap_x_for_y(amount_in) {
            prop_assert_eq!(pool.current_tick, outcome.ending_tick);
            prop_assert_eq!(pool.sqrt_price,   outcome.ending_sqrt_price);
            prop_assert_eq!(pool.liquidity,    outcome.ending_active_liquidity);
        }
    }

    /// Adding then removing the same position fully restores tick map and liquidity.
    #[test]
    fn prop_cl_add_remove_position_is_clean(
        liquidity in 1_000u128..100_000u128,
    ) {
        let mut pool = make_cl_pool(30);
        let liq_before     = pool.liquidity;
        let tick_len_before = pool.tick_map.len();

        pool.add_position(1, make_position(-100, 100, liquidity)).unwrap();
        pool.remove_position(1).unwrap();

        prop_assert_eq!(pool.liquidity,      liq_before,      "liquidity not restored");
        prop_assert_eq!(pool.tick_map.len(), tick_len_before,  "tick map not cleaned");
    }

    /// liquidity_net at lower tick is positive, upper tick is negative (convention).
    #[test]
    fn prop_cl_liquidity_net_convention(
        liquidity in 1_000u128..100_000u128,
    ) {
        let mut pool = make_cl_pool(30);
        pool.add_position(1, make_position(-100, 100, liquidity)).unwrap();

        let lower = pool.tick_map.get(&defi_primitive::amm::concentrated_liquidity::Tick(-100)).unwrap();
        let upper = pool.tick_map.get(&defi_primitive::amm::concentrated_liquidity::Tick(100)).unwrap();

        prop_assert!(lower.liquidity_net > 0, "lower tick net should be positive");
        prop_assert!(upper.liquidity_net < 0, "upper tick net should be negative");
        prop_assert_eq!(lower.liquidity_net, -(upper.liquidity_net));
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// Order Book
// ═════════════════════════════════════════════════════════════════════════════

proptest! {
    /// Book must never be crossed (best_bid >= best_ask) after any orders.
    #[test]
    fn prop_ob_book_never_crossed(
        prices in prop::collection::vec(1u64..1_000u64, 2..20),
        qtys   in prop::collection::vec(1u64..100u64,   2..20),
        sides  in prop::collection::vec(any::<bool>(),  2..20),
    ) {
        let mut book = OrderBook::<TKA, TKB>::new();
        let n = prices.len().min(qtys.len()).min(sides.len());
        for i in 0..n {
            let side = if sides[i] { OrderSide::Bid } else { OrderSide::Ask };
            let order = Order::new_limit(i as u64 + 1, side, prices[i], qtys[i], i as u64);
            let _ = book.place_order(order);
        }
        match (book.best_bid(), book.best_ask()) {
            (Some(bid), Some(ask)) => {
                prop_assert!(ask >= bid, "book crossed: bid={bid} ask={ask}");
            }
            _ => {}
        }
    }

    /// Total fill quantity equals min(bid_qty, ask_qty) when prices cross.
    #[test]
    fn prop_ob_total_fill_equals_min_qty(
        price    in 1u64..1_000u64,
        ask_qty  in 1u64..500u64,
        bid_qty  in 1u64..500u64,
    ) {
        let mut book = OrderBook::<TKA, TKB>::new();
        book.place_order(Order::new_limit(1, OrderSide::Ask, price, ask_qty, 1)).unwrap();
        let trades = book.place_order(Order::new_limit(2, OrderSide::Bid, price, bid_qty, 2)).unwrap();
        let total_filled: u64 = trades.iter().map(|t| t.quantity).sum();
        prop_assert_eq!(total_filled, ask_qty.min(bid_qty));
    }

    /// Execution price must satisfy: ask_limit <= exec_price <= bid_limit.
    #[test]
    fn prop_ob_execution_within_limits(
        ask_price in 50u64..100u64,
        ask_qty   in 1u64..100u64,
        bid_price in 50u64..150u64,
        bid_qty   in 1u64..100u64,
    ) {
        let mut book = OrderBook::<TKA, TKB>::new();
        book.place_order(Order::new_limit(1, OrderSide::Ask, ask_price, ask_qty, 1)).unwrap();
        let trades = book.place_order(Order::new_limit(2, OrderSide::Bid, bid_price, bid_qty, 2)).unwrap();

        if bid_price >= ask_price {
            for t in &trades {
                prop_assert!(t.price <= bid_price,
                    "exec price {} > bid limit {}", t.price, bid_price);
                prop_assert!(t.price >= ask_price,
                    "exec price {} < ask limit {}", t.price, ask_price);
            }
        } else {
            prop_assert!(trades.is_empty(),
                "should not match when bid={bid_price} < ask={ask_price}");
        }
    }

    /// No trades when bid < ask.
    #[test]
    fn prop_ob_no_match_when_spread_positive(
        ask_price in 101u64..500u64,
        bid_price in 1u64..100u64,
        qty       in 1u64..100u64,
    ) {
        let mut book = OrderBook::<TKA, TKB>::new();
        book.place_order(Order::new_limit(1, OrderSide::Ask, ask_price, qty, 1)).unwrap();
        let trades = book.place_order(Order::new_limit(2, OrderSide::Bid, bid_price, qty, 2)).unwrap();
        prop_assert!(trades.is_empty(),
            "expected no match: bid={bid_price} ask={ask_price}");
    }

    /// Fill quantities in all trades are bounded by both order quantities.
    #[test]
    fn prop_ob_fill_qty_bounded_by_orders(
        ask_price in 50u64..100u64,
        ask_qty   in 1u64..200u64,
        bid_qty   in 1u64..200u64,
    ) {
        let mut book = OrderBook::<TKA, TKB>::new();
        book.place_order(Order::new_limit(1, OrderSide::Ask, ask_price, ask_qty, 1)).unwrap();
        let trades = book.place_order(
            Order::new_limit(2, OrderSide::Bid, ask_price, bid_qty, 2)
        ).unwrap();
        for t in &trades {
            prop_assert!(t.quantity <= ask_qty, "fill qty {} > ask_qty {}", t.quantity, ask_qty);
            prop_assert!(t.quantity <= bid_qty, "fill qty {} > bid_qty {}", t.quantity, bid_qty);
        }
    }

    /// After cancellation, order is absent from book and liquidity.
    #[test]
    fn prop_ob_cancelled_order_absent(
        price in 1u64..1_000u64,
        qty   in 1u64..100u64,
    ) {
        let mut book = OrderBook::<TKA, TKB>::new();
        let order = Order::new_limit(1, OrderSide::Bid, price, qty, 1);
        book.place_order(order).unwrap();
        book.cancel_order(1).unwrap();

        prop_assert_eq!(book.best_bid(), None);
        let (bid_liq, _) = book.total_liquidity();
        prop_assert_eq!(bid_liq, 0u128);
    }

    /// Price-time priority: earlier order at same price matches first.
    #[test]
    fn prop_ob_price_time_priority(
        price in 1u64..1_000u64,
        qty   in 1u64..50u64,
    ) {
        let mut book = OrderBook::<TKA, TKB>::new();
        book.place_order(Order::new_limit(1, OrderSide::Ask, price, qty, 1)).unwrap(); // earlier
        book.place_order(Order::new_limit(2, OrderSide::Ask, price, qty, 2)).unwrap(); // later

        let trades = book.place_order(
            Order::new_limit(3, OrderSide::Bid, price, qty, 3)
        ).unwrap();

        prop_assert!(!trades.is_empty());
        prop_assert_eq!(trades[0].ask_order_id, 1,
            "earlier ask (id=1) should match first, got id={}", trades[0].ask_order_id);
    }

    /// Total resting liquidity decreases by exactly the filled amount after a trade.
    #[test]
    fn prop_ob_liquidity_decreases_by_fill(
        ask_price in 50u64..100u64,
        ask_qty   in 10u64..100u64,
        bid_qty   in 1u64..9u64, // keep bid_qty < ask_qty so ask partially remains
    ) {
        let mut book = OrderBook::<TKA, TKB>::new();
        book.place_order(Order::new_limit(1, OrderSide::Ask, ask_price, ask_qty, 1)).unwrap();
        let (_, asks_before) = book.total_liquidity();

        let trades = book.place_order(
            Order::new_limit(2, OrderSide::Bid, ask_price, bid_qty, 2)
        ).unwrap();

        let filled: u64 = trades.iter().map(|t| t.quantity).sum();
        let (_, asks_after) = book.total_liquidity();
        prop_assert_eq!(asks_after, asks_before - filled as u128,
    "ask liquidity should decrease by exactly {}", filled);
    }
}