use crate::{
    error::{DefiError, DefiResult},
    token::{Pair, TokenMarker},
};
use std::{
    collections::{BTreeMap, HashMap},
    marker::PhantomData,
};

pub const SCALE: u128 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tick(pub i32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickRange {
    pub lower: Tick,
    pub upper: Tick,
}

impl TickRange {
    pub fn new(lower: i32, upper: i32) -> DefiResult<Self> {
        if lower >= upper {
            return Err(DefiError::InvalidTickRange { lower, upper });
        }

        Ok(Self {
            lower: Tick(lower),
            upper: Tick(upper),
        })
    }

    pub fn in_range(&self, tick: Tick) -> bool {
        tick.0 >= self.lower.0 && tick.0 < self.upper.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    pub range: TickRange,
    pub owner: String,
    pub liquidity: u128,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TickInfo {
    /// Net liquidity change on upward crossing.
    pub liquidity_net: i128,
    /// Sum of all position liquidities referencing this tick.
    /// Zero → tick is removed from the map.
    pub liquidity_gross: u128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwapStep {
    pub tick_reached: Tick,
    pub amount_in_consumed: u128,
    pub amount_out_produced: u128,
    pub fee_charged: u128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwapOutcome {
    pub amount_in: u128,
    pub amount_out: u128,
    pub total_fee: u128,
    pub ending_tick: Tick,
    pub ending_sqrt_price: u128,
    pub ending_active_liquidity: u128,
    pub steps: Vec<SwapStep>,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct ConcentratedLiquidityPool<X: TokenMarker, Y: TokenMarker> {
    /// Fee in basis points (e.g. 30 = 0.30%)
    pub fee_bps: u32,
    pub sqrt_price: u128,
    pub liquidity: u128,
    pub positions: HashMap<u64, Position>,
    pub current_tick: Tick,
    /// Sparse map of initialized ticks.
    pub tick_map: BTreeMap<Tick, TickInfo>,
    pair: PhantomData<Pair<X, Y>>,
}

impl<X: TokenMarker, Y: TokenMarker> ConcentratedLiquidityPool<X, Y> {
    pub fn new(sqrt_price: u128, initial_tick: i32, fee_bps: u32) -> DefiResult<Self> {
        if sqrt_price == 0 {
            return Err(DefiError::InvalidReserves);
        }

        if fee_bps >= 10_000 {
            return Err(DefiError::InvalidFee(fee_bps));
        }

        Ok(Self {
            fee_bps,
            sqrt_price,
            liquidity: 0,
            current_tick: Tick(initial_tick),
            positions: HashMap::new(),
            tick_map: BTreeMap::new(),
            pair: PhantomData,
        })
    }

    pub fn current_price(&self) -> DefiResult<u128> {
        // see if you can use net_fee like in compute_out
        let squared = self
            .sqrt_price
            .checked_mul(self.sqrt_price)
            .ok_or(DefiError::MathOverflow)?;

        squared.checked_div(SCALE).ok_or(DefiError::DivisionByZero)
    }

    pub fn add_position(&mut self, position_id: u64, position: Position) -> DefiResult<()> {
        if position.liquidity == 0 {
            return Err(DefiError::InvalidAmount);
        }

        self.update_tick(
            position.range.lower,
            position.liquidity,
            position.liquidity as i128,
            true,
        )?;
        self.update_tick(
            position.range.upper,
            position.liquidity,
            -(position.liquidity as i128),
            true,
        )?;

        if position.range.in_range(self.current_tick) {
            self.liquidity = self
                .liquidity
                .checked_add(position.liquidity)
                .ok_or(DefiError::MathOverflow)?;
        }

        self.positions.insert(position_id, position);
        Ok(())
    }

    pub fn remove_position(&mut self, position_id: u64) -> DefiResult<Position> {
        let position = self
            .positions
            .remove(&position_id)
            .ok_or(DefiError::PositionNotFound)?;

        self.update_tick(
            position.range.lower,
            position.liquidity,
            -(position.liquidity as i128),
            false,
        )?;
        self.update_tick(
            position.range.upper,
            position.liquidity,
            position.liquidity as i128,
            false,
        )?;

        if position.range.in_range(self.current_tick) {
            self.liquidity = self
                .liquidity
                .checked_sub(position.liquidity)
                .ok_or(DefiError::InsufficientLiquidity { have: 0, need: 1 })?;
        }

        Ok(position)
    }

    fn update_tick(
        &mut self,
        tick: Tick,
        liquidity_delta: u128,
        liquidity_net_delta: i128,
        is_add: bool, // true = adding, false = removing
    ) -> DefiResult<()> {
        let state = self.tick_map.entry(tick).or_default();

        if is_add {
            state.liquidity_gross = state
                .liquidity_gross
                .checked_add(liquidity_delta)
                .ok_or(DefiError::MathOverflow)?;
        } else {
            state.liquidity_gross = state
                .liquidity_gross
                .checked_sub(liquidity_delta)
                .ok_or(DefiError::ZeroLiquidity)?;
        }

        state.liquidity_net = state
            .liquidity_net
            .checked_add(liquidity_net_delta)
            .ok_or(DefiError::MathOverflow)?;

        if state.liquidity_gross == 0 {
            self.tick_map.remove(&tick);
        }
        Ok(())
    }

    pub fn quote_x_for_y(&self, amount_in: u128) -> DefiResult<SwapOutcome> {
        self.compute_out(amount_in, true)
    }

    pub fn quote_y_for_x(&self, amount_in: u128) -> DefiResult<SwapOutcome> {
        self.compute_out(amount_in, false)
    }

    pub fn swap_x_for_y(&mut self, amount_in: u128) -> DefiResult<SwapOutcome> {
        let outcome = self.compute_out(amount_in, true)?;
        self.current_tick = outcome.ending_tick;
        self.sqrt_price = outcome.ending_sqrt_price;
        self.liquidity = outcome.ending_active_liquidity;
        Ok(outcome)
    }

    pub fn swap_y_for_x(&mut self, amount_in: u128) -> DefiResult<SwapOutcome> {
        let outcome = self.compute_out(amount_in, false)?;
        self.current_tick = outcome.ending_tick;
        self.sqrt_price = outcome.ending_sqrt_price;
        self.liquidity = outcome.ending_active_liquidity;
        Ok(outcome)
    }

    fn compute_out(&self, amount_in: u128, zero_for_one: bool) -> DefiResult<SwapOutcome> {
        if amount_in == 0 {
            return Err(DefiError::InvalidAmount);
        }
        if self.liquidity == 0 {
            return Err(DefiError::ZeroLiquidity);
        }

        let mut remaining_in = amount_in;
        let mut total_out = 0u128;
        let mut total_fee = 0u128;
        let mut steps = Vec::new();
        let mut working_tick = self.current_tick;
        let mut working_sqrt_price = self.sqrt_price;
        let mut working_liquidity = self.liquidity;

        while remaining_in > 0 && working_liquidity > 0 {
            // Find next initialized tick in the swap direction
            let next_tick = if zero_for_one {
                self.next_lower_tick(working_tick)
            } else {
                self.next_upper_tick(working_tick)
            };

            let Some(boundary_tick) = next_tick else {
                break; // no more initialized ticks — liquidity exhausted
            };

            let boundary_sqrt_price = tick_to_sqrt_price(boundary_tick)?;

            // ── Compute max effective input to reach boundary and output at boundary ──

            let (max_effective_to_boundary, output_at_boundary) = if zero_for_one {
                // X→Y: price decreases, sp_current → sp_boundary (lower)
                //
                // max_x_net = L * (sp_c - sp_b) * SCALE / (sp_c * sp_b)
                // y_out     = L * (sp_c - sp_b) / SCALE
                let price_delta = working_sqrt_price.saturating_sub(boundary_sqrt_price);

                let sp_product = working_sqrt_price
                    .checked_mul(boundary_sqrt_price)
                    .ok_or(DefiError::MathOverflow)?
                    .checked_div(SCALE)
                    .ok_or(DefiError::DivisionByZero)?;

                let max_x = working_liquidity
                    .checked_mul(price_delta)
                    .ok_or(DefiError::MathOverflow)?
                    .checked_div(sp_product.max(1))
                    .ok_or(DefiError::DivisionByZero)?;

                let y_out = working_liquidity
                    .checked_mul(price_delta)
                    .ok_or(DefiError::MathOverflow)?
                    .checked_div(SCALE)
                    .ok_or(DefiError::DivisionByZero)?;

                (max_x, y_out)
            } else {
                // Y→X: price increases, sp_current → sp_boundary (higher)
                //
                // max_y_net = L * (sp_b - sp_c) / SCALE
                // x_out     = L * (sp_b - sp_c) * SCALE / (sp_c * sp_b)
                let price_delta = boundary_sqrt_price.saturating_sub(working_sqrt_price);

                let sp_product = working_sqrt_price
                    .checked_mul(boundary_sqrt_price)
                    .ok_or(DefiError::MathOverflow)?
                    .checked_div(SCALE)
                    .ok_or(DefiError::DivisionByZero)?;

                let max_y = working_liquidity
                    .checked_mul(price_delta)
                    .ok_or(DefiError::MathOverflow)?
                    .checked_div(SCALE)
                    .ok_or(DefiError::DivisionByZero)?;

                let x_out = working_liquidity
                    .checked_mul(price_delta)
                    .ok_or(DefiError::MathOverflow)?
                    .checked_div(sp_product.max(1))
                    .ok_or(DefiError::DivisionByZero)?;

                (max_y, x_out)
            };

            // Zero-width range — cross tick immediately with no fill
            if max_effective_to_boundary == 0 {
                let new_liquidity =
                    self.apply_tick_crossing(working_liquidity, boundary_tick, zero_for_one)?;
                working_tick = if zero_for_one {
                    Tick(boundary_tick.0 - 1)
                } else {
                    boundary_tick
                };
                working_sqrt_price = boundary_sqrt_price;
                working_liquidity = new_liquidity;
                continue;
            }

            // Compute effective input after stripping fee from what remains
            let fee_on_remaining = remaining_in
                .checked_mul(self.fee_bps as u128)
                .ok_or(DefiError::MathOverflow)?
                / 10_000;
            let effective_remaining = remaining_in
                .checked_sub(fee_on_remaining)
                .ok_or(DefiError::MathOverflow)?;

            if effective_remaining >= max_effective_to_boundary {
                // ── Full step: consume exactly enough to reach the boundary ────────
                let consume_gross =
                    gross_up_with_fee(max_effective_to_boundary, self.fee_bps as u16)?;
                let actual_fee = consume_gross
                    .checked_sub(max_effective_to_boundary)
                    .ok_or(DefiError::MathOverflow)?;

                total_out = total_out
                    .checked_add(output_at_boundary)
                    .ok_or(DefiError::MathOverflow)?;
                total_fee = total_fee
                    .checked_add(actual_fee)
                    .ok_or(DefiError::MathOverflow)?;
                remaining_in = remaining_in.saturating_sub(consume_gross);

                steps.push(SwapStep {
                    tick_reached: boundary_tick,
                    amount_in_consumed: consume_gross,
                    amount_out_produced: output_at_boundary,
                    fee_charged: actual_fee,
                });

                // Cross the tick — update active liquidity
                let new_liquidity =
                    self.apply_tick_crossing(working_liquidity, boundary_tick, zero_for_one)?;
                working_tick = if zero_for_one {
                    Tick(boundary_tick.0 - 1)
                } else {
                    boundary_tick
                };
                working_sqrt_price = boundary_sqrt_price;
                working_liquidity = new_liquidity;
            } else {
                // ── Partial fill: input runs out before reaching the boundary ──────
                //
                // Consume all effective_remaining, compute how far price actually
                // moves, then derive output from that real price movement.
                let consume_effective = effective_remaining;

                // Cap at remaining_in to guard against ceiling-division rounding up
                // gross_up by 1 unit beyond what the user provided.
                let consume_gross =
                    gross_up_with_fee(consume_effective, self.fee_bps as u16)?.min(remaining_in);

                let actual_fee = consume_gross
                    .checked_sub(consume_effective)
                    .ok_or(DefiError::MathOverflow)?;

                let (output, new_sqrt_price) = if zero_for_one {
                    // Solve for new_sp given x_net consumed:
                    //   x_net = L * (sp_c - sp_n) * SCALE / (sp_c * sp_n)
                    //
                    // Rearranged to avoid overflow:
                    //   new_sp = L * sp_c / (x_net * sp_c / SCALE + L)
                    let denom = consume_effective
                        .checked_mul(working_sqrt_price)
                        .ok_or(DefiError::MathOverflow)?
                        .checked_div(SCALE)
                        .ok_or(DefiError::DivisionByZero)?
                        .checked_add(working_liquidity)
                        .ok_or(DefiError::MathOverflow)?;

                    let new_sp = working_liquidity
                        .checked_mul(working_sqrt_price)
                        .ok_or(DefiError::MathOverflow)?
                        .checked_div(denom)
                        .ok_or(DefiError::DivisionByZero)?;

                    // y_out = L * (sp_current - new_sp) / SCALE
                    let price_moved = working_sqrt_price.saturating_sub(new_sp);
                    let out = working_liquidity
                        .checked_mul(price_moved)
                        .ok_or(DefiError::MathOverflow)?
                        .checked_div(SCALE)
                        .ok_or(DefiError::DivisionByZero)?;

                    (out, new_sp)
                } else {
                    // new_sp = sp_current + y_net * SCALE / L
                    let new_sp = working_sqrt_price
                        .checked_add(
                            consume_effective
                                .checked_mul(SCALE)
                                .ok_or(DefiError::MathOverflow)?
                                .checked_div(working_liquidity)
                                .ok_or(DefiError::DivisionByZero)?,
                        )
                        .ok_or(DefiError::MathOverflow)?;

                    // x_out = L * (new_sp - sp_current) * SCALE / (sp_current * new_sp)
                    let price_moved = new_sp.saturating_sub(working_sqrt_price);
                    let sp_product = working_sqrt_price
                        .checked_mul(new_sp)
                        .ok_or(DefiError::MathOverflow)?
                        .checked_div(SCALE)
                        .ok_or(DefiError::DivisionByZero)?;

                    let out = working_liquidity
                        .checked_mul(price_moved)
                        .ok_or(DefiError::MathOverflow)?
                        .checked_div(sp_product.max(1))
                        .ok_or(DefiError::DivisionByZero)?;

                    (out, new_sp)
                };

                total_out = total_out
                    .checked_add(output)
                    .ok_or(DefiError::MathOverflow)?;
                total_fee = total_fee
                    .checked_add(actual_fee)
                    .ok_or(DefiError::MathOverflow)?;
                remaining_in = remaining_in.saturating_sub(consume_gross);

                steps.push(SwapStep {
                    tick_reached: working_tick,
                    amount_in_consumed: consume_gross,
                    amount_out_produced: output,
                    fee_charged: actual_fee,
                });

                working_sqrt_price = new_sqrt_price;
                working_tick = sqrt_price_to_tick(new_sqrt_price);
                break; // partial fill always ends the loop
            }
        }

        if total_out == 0 {
            return Err(DefiError::ZeroLiquidity);
        }

        Ok(SwapOutcome {
            amount_in,
            amount_out: total_out,
            total_fee,
            ending_tick: working_tick,
            ending_sqrt_price: working_sqrt_price,
            ending_active_liquidity: working_liquidity,
            steps,
        })
    }

    fn apply_tick_crossing(
        &self,
        current_liquidity: u128,
        tick: Tick,
        zero_for_one: bool,
    ) -> DefiResult<u128> {
        let tick_state = self.tick_map.get(&tick).ok_or(DefiError::TickNotFound)?;

        if zero_for_one {
            apply_net_liquidity(current_liquidity, -tick_state.liquidity_net)
        } else {
            apply_net_liquidity(current_liquidity, tick_state.liquidity_net)
        }
    }

    fn next_lower_tick(&self, current_tick: Tick) -> Option<Tick> {
        self.tick_map
            .range(..=current_tick)
            .next_back()
            .map(|(tick, _)| *tick)
    }

    fn next_upper_tick(&self, current_tick: Tick) -> Option<Tick> {
        self.tick_map
            .range((Tick(current_tick.0 + 1))..)
            .next()
            .map(|(tick, _)| *tick)
    }
}

fn apply_net_liquidity(current: u128, delta: i128) -> DefiResult<u128> {
    if delta >= 0 {
        current
            .checked_add(delta as u128)
            .ok_or(DefiError::MathOverflow)
    } else {
        current
            .checked_sub((-delta) as u128)
            .ok_or(DefiError::ZeroLiquidity)
    }
}

fn gross_up_with_fee(effective: u128, fee_bps: u16) -> DefiResult<u128> {
    if fee_bps >= 10_000 {
        return Err(DefiError::InvalidAmount);
    }

    effective
        .checked_mul(10_000)
        .ok_or(DefiError::MathOverflow)?
        .checked_add((10_000 - fee_bps - 1) as u128)
        .ok_or(DefiError::MathOverflow)?
        .checked_div((10_000 - fee_bps) as u128)
        .ok_or(DefiError::DivisionByZero)
}

fn tick_to_sqrt_price(tick: Tick) -> DefiResult<u128> {
    let base = SCALE as f64;
    let ratio = 1.0001_f64.powi(tick.0);
    let sqrt_ratio = ratio.sqrt();
    let scaled = sqrt_ratio * base;

    if !scaled.is_finite() || scaled <= 0.0 {
        return Err(DefiError::PriceOutOfRange);
    }

    Ok(scaled as u128)
}

fn sqrt_price_to_tick(sqrt_price: u128) -> Tick {
    // sqrt_price = sqrt(1.0001^tick) * SCALE
    // → tick = 2 * log(sqrt_price / SCALE) / log(1.0001)
    let sp = sqrt_price as f64 / SCALE as f64;
    let tick = (2.0 * sp.ln() / 1.0001_f64.ln()).floor() as i32;
    Tick(tick)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::DefiError;

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    struct USDC;

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    struct BTC;

    impl crate::token::TokenMarker for BTC {}
    impl crate::token::TokenMarker for USDC {}

    fn make_pool() -> ConcentratedLiquidityPool<USDC, BTC> {
        ConcentratedLiquidityPool::new(SCALE, 0, 30).unwrap()
    }

    fn make_position(lower: i32, upper: i32, liquidity: u128) -> Position {
        Position {
            range: TickRange::new(lower, upper).unwrap(),
            owner: "alice".to_string(),
            liquidity,
        }
    }

    #[test]
    fn new_rejects_zero_sqrt_price() {
        let result = ConcentratedLiquidityPool::<USDC, BTC>::new(0, 0, 30);

        assert_eq!(result, Err(DefiError::InvalidReserves));
    }

    #[test]
    fn new_rejects_invalid_fee() {
        let result = ConcentratedLiquidityPool::<USDC, BTC>::new(SCALE, 0, 10_000);

        assert_eq!(result, Err(DefiError::InvalidFee(10_000)));
    }

    #[test]
    fn tick_range_rejects_invalid_bounds() {
        let result = TickRange::new(10, 10);
        assert_eq!(
            result,
            Err(DefiError::InvalidTickRange {
                lower: 10,
                upper: 10,
            })
        );
    }

    #[test]
    fn tick_range_is_lower_inclusive_upper_exclusive() {
        let range = TickRange::new(-10, 10).unwrap();

        assert!(range.in_range(Tick(-10)));
        assert!(range.in_range(Tick(0)));
        assert!(!range.in_range(Tick(10)));
    }

    #[test]
    fn add_position_rejects_zero_liquidity() {
        let mut pool = make_pool();
        let position = make_position(-100, 100, 0);

        let result = pool.add_position(1, position);
        assert_eq!(result, Err(DefiError::InvalidAmount));
    }

    #[test]
    fn add_position_updates_positions_and_tick_map() {
        let mut pool = make_pool();
        let position = make_position(-100, 100, 1_000);

        pool.add_position(1, position).unwrap();

        assert!(pool.positions.contains_key(&1));
        assert!(pool.tick_map.contains_key(&Tick(-100)));
        assert!(pool.tick_map.contains_key(&Tick(100)));

        let lower = pool.tick_map.get(&Tick(-100)).unwrap();
        let upper = pool.tick_map.get(&Tick(100)).unwrap();

        assert_eq!(lower.liquidity_gross, 1_000);
        assert_eq!(lower.liquidity_net, 1_000);
        assert_eq!(upper.liquidity_gross, 1_000);
        assert_eq!(upper.liquidity_net, -1_000);
    }

    #[test]
    fn add_in_range_position_increases_active_liquidity() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 5_000))
            .unwrap();

        assert_eq!(pool.liquidity, 5_000);
    }

    #[test]
    fn add_out_of_range_position_does_not_increase_active_liquidity() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(10, 100, 5_000)).unwrap();

        assert_eq!(pool.liquidity, 0);
    }

    #[test]
    fn remove_position_removes_ticks_when_last_position_removed() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 5_000))
            .unwrap();

        let removed = pool.remove_position(1).unwrap();

        assert_eq!(removed.liquidity, 5_000);
        assert!(!pool.positions.contains_key(&1));
        assert!(!pool.tick_map.contains_key(&Tick(-100)));
        assert!(!pool.tick_map.contains_key(&Tick(100)));
        assert_eq!(pool.liquidity, 0);
    }

    #[test]
    fn remove_position_rejects_unknown_id() {
        let mut pool = make_pool();
        let result = pool.remove_position(999);

        assert_eq!(result, Err(DefiError::PositionNotFound));
    }

    #[test]
    fn current_price_at_scale_is_one_to_one() {
        let pool = make_pool();
        let price = pool.current_price().unwrap();

        assert_eq!(price, SCALE);
    }

    #[test]
    fn quote_rejects_zero_amount() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 10_000))
            .unwrap();

        assert_eq!(pool.quote_x_for_y(0), Err(DefiError::InvalidAmount));
        assert_eq!(pool.quote_y_for_x(0), Err(DefiError::InvalidAmount));
    }

    #[test]
    fn quote_rejects_zero_liquidity_pool() {
        let pool = make_pool();

        assert_eq!(pool.quote_x_for_y(100), Err(DefiError::ZeroLiquidity));
        assert_eq!(pool.quote_y_for_x(100), Err(DefiError::ZeroLiquidity));
    }

    #[test]
    fn quote_x_for_y_produces_output_and_steps() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let outcome = pool.quote_x_for_y(1_000).unwrap();

        assert!(outcome.amount_out > 0);
        assert!(!outcome.steps.is_empty());
        assert_eq!(outcome.amount_in, 1_000);
    }

    #[test]
    fn quote_does_not_mutate_state() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let tick_before = pool.current_tick;
        let sqrt_before = pool.sqrt_price;
        let liq_before = pool.liquidity;

        let _ = pool.quote_x_for_y(1_000).unwrap();

        assert_eq!(pool.current_tick, tick_before);
        assert_eq!(pool.sqrt_price, sqrt_before);
        assert_eq!(pool.liquidity, liq_before);
    }

    #[test]
    fn swap_mutates_state_to_match_outcome() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let outcome = pool.swap_x_for_y(1_000).unwrap();

        assert_eq!(pool.current_tick, outcome.ending_tick);
        assert_eq!(pool.sqrt_price, outcome.ending_sqrt_price);
        assert_eq!(pool.liquidity, outcome.ending_active_liquidity);
    }

    #[test]
    fn swap_x_for_y_and_y_for_x_both_work() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-500, 500, 200_000))
            .unwrap();

        let out_xy = pool.quote_x_for_y(1_000).unwrap();
        let out_yx = pool.quote_y_for_x(1_000).unwrap();

        assert!(out_xy.amount_out > 0);
        assert!(out_yx.amount_out > 0);
    }

    #[test]
    fn crossing_tick_can_change_active_liquidity() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-200, 10, 5_000))
            .unwrap();
        pool.add_position(2, make_position(-50, 200, 8_000))
            .unwrap();

        let before = pool.liquidity;
        let outcome = pool.swap_x_for_y(50_000).unwrap();

        assert!(outcome.amount_out > 0);
        assert!(outcome.ending_active_liquidity <= before);
    }

    #[test]
    fn tick_to_sqrt_price_and_back_is_roughly_consistent() {
        for tick in [-100, -10, 0, 10, 100] {
            let sp = tick_to_sqrt_price(Tick(tick)).unwrap();
            let roundtrip = sqrt_price_to_tick(sp);

            assert!(
                (roundtrip.0 - tick).abs() <= 1,
                "tick={tick}, roundtrip={}",
                roundtrip.0
            );
        }
    }

    #[test]
    fn gross_up_with_fee_is_never_less_than_effective() {
        let effective = 1_000u128;
        let gross = gross_up_with_fee(effective, 30).unwrap();

        assert!(gross >= effective);
    }

    #[test]
    fn apply_net_liquidity_adds_and_subtracts_correctly() {
        assert_eq!(apply_net_liquidity(1_000, 500).unwrap(), 1_500);
        assert_eq!(apply_net_liquidity(1_000, -500).unwrap(), 500);
    }

    // ── Price direction invariants ────────────────────────────────────────────────

    #[test]
    fn swap_x_for_y_decreases_sqrt_price() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let sp_before = pool.sqrt_price;
        pool.swap_x_for_y(1_000).unwrap();
        assert!(
            pool.sqrt_price < sp_before,
            "X→Y should decrease sqrt_price: before={sp_before} after={}",
            pool.sqrt_price
        );
    }

    #[test]
    fn swap_y_for_x_increases_sqrt_price() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let sp_before = pool.sqrt_price;
        pool.swap_y_for_x(1_000).unwrap();
        assert!(
            pool.sqrt_price > sp_before,
            "Y→X should increase sqrt_price: before={sp_before} after={}",
            pool.sqrt_price
        );
    }

    // ── quote_y_for_x direction bug ───────────────────────────────────────────────

    // This test catches the bug where quote_y_for_x passes zero_for_one=true
    // (same as quote_x_for_y). A Y→X swap should increase sqrt_price, not decrease it.
    #[test]
    fn quote_y_for_x_increases_price_direction() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let sp_before = pool.sqrt_price;
        let outcome = pool.quote_y_for_x(1_000).unwrap();

        // Y→X pushes price up — ending sqrt price should be above current
        assert!(
            outcome.ending_sqrt_price > sp_before,
            "quote_y_for_x should yield higher ending price: before={sp_before} after={}",
            outcome.ending_sqrt_price
        );
    }

    #[test]
    fn quote_x_for_y_and_y_for_x_give_different_outcomes() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let out_xy = pool.quote_x_for_y(1_000).unwrap();
        let out_yx = pool.quote_y_for_x(1_000).unwrap();

        // They should move price in opposite directions
        assert_ne!(
            out_xy.ending_sqrt_price, out_yx.ending_sqrt_price,
            "X→Y and Y→X should yield different ending prices"
        );
        assert!(out_xy.ending_sqrt_price < pool.sqrt_price);
        assert!(out_yx.ending_sqrt_price > pool.sqrt_price);
    }

    // ── Fee behavior ──────────────────────────────────────────────────────────────

    #[test]
    fn swap_with_nonzero_fee_charges_fee() {
        let mut pool = make_pool(); // 30 bps fee
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let outcome = pool.swap_x_for_y(10_000).unwrap();
        assert!(outcome.total_fee > 0, "expected fee > 0 for 30bps pool");
    }

    #[test]
    fn zero_fee_pool_charges_no_fee() {
        let mut pool = ConcentratedLiquidityPool::<USDC, BTC>::new(SCALE, 0, 0).unwrap();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let outcome = pool.swap_x_for_y(10_000).unwrap();
        assert_eq!(outcome.total_fee, 0);
    }

    #[test]
    fn higher_fee_gives_less_output() {
        let mut pool_low = ConcentratedLiquidityPool::<USDC, BTC>::new(SCALE, 0, 5).unwrap();
        let mut pool_high = ConcentratedLiquidityPool::<USDC, BTC>::new(SCALE, 0, 500).unwrap();

        pool_low
            .add_position(1, make_position(-100, 100, 100_000))
            .unwrap();
        pool_high
            .add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        // Input 100 is well below the ~501 threshold to sweep the range,
        // guaranteeing a partial fill where fee directly reduces output.
        let out_low = pool_low.quote_x_for_y(100).unwrap();
        let out_high = pool_high.quote_x_for_y(100).unwrap();

        assert!(
            out_low.amount_out > out_high.amount_out,
            "higher fee should give less output: low={} high={}",
            out_low.amount_out,
            out_high.amount_out
        );
    }

    #[test]
    fn fee_in_steps_sums_to_total_fee() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let outcome = pool.swap_x_for_y(5_000).unwrap();
        let step_fee_sum: u128 = outcome.steps.iter().map(|s| s.fee_charged).sum();
        assert_eq!(step_fee_sum, outcome.total_fee);
    }

    #[test]
    fn amount_in_consumed_in_steps_does_not_exceed_input() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let outcome = pool.swap_x_for_y(5_000).unwrap();
        let consumed: u128 = outcome.steps.iter().map(|s| s.amount_in_consumed).sum();
        assert!(consumed <= 5_000, "consumed={consumed} > amount_in=5000");
    }

    // ── Quote matches swap ────────────────────────────────────────────────────────

    #[test]
    fn quote_x_for_y_matches_swap_output() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let quoted = pool.quote_x_for_y(2_000).unwrap();
        let actual = pool.swap_x_for_y(2_000).unwrap();

        assert_eq!(quoted.amount_out, actual.amount_out);
        assert_eq!(quoted.total_fee, actual.total_fee);
        assert_eq!(quoted.ending_tick, actual.ending_tick);
    }

    #[test]
    fn quote_y_for_x_matches_swap_output() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let quoted = pool.quote_y_for_x(2_000).unwrap();
        let actual = pool.swap_y_for_x(2_000).unwrap();

        assert_eq!(quoted.amount_out, actual.amount_out);
        assert_eq!(quoted.total_fee, actual.total_fee);
        assert_eq!(quoted.ending_tick, actual.ending_tick);
    }

    // ── Tick crossing mechanics ───────────────────────────────────────────────────

    #[test]
    fn tick_crossing_upward_increases_liquidity() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-200, 10, 5_000))
            .unwrap();
        pool.add_position(2, make_position(10, 5_000, 8_000))
            .unwrap(); // upper far away

        let liq_before = pool.liquidity;
        assert_eq!(liq_before, 5_000);

        pool.swap_y_for_x(500).unwrap();

        assert!(
            pool.liquidity > liq_before,
            "crossing tick 10 upward should increase liquidity: before={liq_before} after={}",
            pool.liquidity
        );
    }

    #[test]
    fn tick_crossing_downward_decreases_liquidity() {
        // Position [-100, 100] active (L=5000). Large X→Y pushes price below -100.
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 5_000))
            .unwrap();

        let outcome = pool.swap_x_for_y(999_999_999).unwrap();

        // After exiting the range, active liquidity should have decreased
        assert!(
            outcome.ending_active_liquidity < 5_000,
            "exiting range should reduce liquidity, got={}",
            outcome.ending_active_liquidity
        );
    }

    #[test]
    fn overlapping_positions_liquidity_net_accumulates_at_shared_tick() {
        // Two positions sharing tick 50 as a boundary:
        //   pos1: [-100, 50, L=3000] → tick 50: net -= 3000
        //   pos2: [50, 200, L=2000]  → tick 50: net += 2000
        // net at tick 50 = -3000 + 2000 = -1000
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 50, 3_000))
            .unwrap();
        pool.add_position(2, make_position(50, 200, 2_000)).unwrap();

        let t50 = pool.tick_map.get(&Tick(50)).unwrap();
        assert_eq!(t50.liquidity_net, -3_000 + 2_000);
        assert_eq!(t50.liquidity_gross, 5_000); // both reference it
    }

    #[test]
    fn multi_step_swap_produces_multiple_steps() {
        // Three adjacent ranges — a large enough swap should produce multiple steps
        let mut pool = make_pool();
        pool.add_position(1, make_position(-300, -100, 5_000))
            .unwrap();
        pool.add_position(2, make_position(-100, 0, 5_000)).unwrap();
        pool.add_position(3, make_position(0, 200, 5_000)).unwrap();

        let outcome = pool.swap_x_for_y(999_999_999).unwrap();

        assert!(
            outcome.steps.len() > 1,
            "large swap across multiple ranges should produce multiple steps, got={}",
            outcome.steps.len()
        );
    }

    // ── Position management ───────────────────────────────────────────────────────

    #[test]
    fn two_positions_same_range_accumulate_liquidity() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 3_000))
            .unwrap();
        pool.add_position(2, make_position(-100, 100, 2_000))
            .unwrap();

        assert_eq!(pool.liquidity, 5_000);

        let lower = pool.tick_map.get(&Tick(-100)).unwrap();
        assert_eq!(lower.liquidity_gross, 5_000);
        assert_eq!(lower.liquidity_net, 5_000);
    }

    #[test]
    fn remove_one_of_two_positions_leaves_other_active() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 3_000))
            .unwrap();
        pool.add_position(2, make_position(-100, 100, 2_000))
            .unwrap();

        pool.remove_position(1).unwrap();

        assert_eq!(pool.liquidity, 2_000);
        assert!(
            pool.tick_map.contains_key(&Tick(-100)),
            "tick should remain while position 2 still references it"
        );
    }

    #[test]
    fn remove_out_of_range_position_does_not_change_active_liquidity() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 5_000))
            .unwrap(); // in range
        pool.add_position(2, make_position(50, 200, 3_000)).unwrap(); // out of range (tick 0 < 50)

        let liq_before = pool.liquidity;
        pool.remove_position(2).unwrap();

        assert_eq!(
            pool.liquidity, liq_before,
            "removing out-of-range position should not change active liquidity"
        );
    }

    // ── SwapOutcome fields ────────────────────────────────────────────────────────

    #[test]
    fn swap_outcome_amount_in_field_matches_input() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let outcome = pool.swap_x_for_y(7_777).unwrap();
        assert_eq!(outcome.amount_in, 7_777);
    }

    #[test]
    fn swap_outcome_output_is_positive() {
        let mut pool = make_pool();
        pool.add_position(1, make_position(-100, 100, 100_000))
            .unwrap();

        let outcome = pool.swap_x_for_y(1_000).unwrap();
        assert!(outcome.amount_out > 0);
        assert!(!outcome.steps.is_empty());
    }
}
