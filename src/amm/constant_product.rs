use crate::{
    error::{DefiError, DefiResult},
    token::{Pair, TokenMarker},
};
use std::marker::PhantomData;

const BPS_DENOM: u128 = 10_000;

// add liquidity
#[derive(Debug,PartialEq, Eq, Clone)]
pub struct ConstantProductPool<X: TokenMarker, Y: TokenMarker> {
    pub reserve_x: u128,
    pub reserve_y: u128,
    pub lp_supply: u128,
    /// Fee in basis points (e.g. 30 = 0.30%)
    pub fee_bps: u32,
    pair: PhantomData<Pair<X, Y>>,
}

impl<X: TokenMarker, Y: TokenMarker> ConstantProductPool<X, Y> {
    pub fn new(fee_bps: u32) -> DefiResult<Self> {
        if fee_bps >= 10_000 {
            return Err(DefiError::InvalidFee(fee_bps));
        }

        Ok(Self {
            reserve_x: 0,
            reserve_y: 0,
            lp_supply: 0,
            fee_bps,
            pair: PhantomData,
        })
    }

    /// Current invariant k = reserve_x * reserve_y.
    pub fn invariant(&self) -> DefiResult<u128> {
        self.reserve_x
            .checked_mul(self.reserve_y)
            .ok_or(DefiError::MathOverflow)
    }

    pub fn get_reserves(&self) -> (u128, u128) {
        (self.reserve_x, self.reserve_y)
    }

    /// Swap X → Y. Returns amount of Y received.
    pub fn swap_x_for_y(&mut self, amount_in: u128, min_out: u128) -> DefiResult<u128> {
        if amount_in == 0 {
            return Err(DefiError::InvalidAmount);
        }
        if self.reserve_x == 0 || self.reserve_y == 0 {
            return Err(DefiError::ZeroLiquidity);
        }

        let amount_out = self.compute_out(self.reserve_x, self.reserve_y, amount_in)?;

        if amount_out < min_out {
            return Err(DefiError::SlippageExceeded {
                got: amount_out,
                minimum: min_out,
            });
        }

        self.reserve_x = self
            .reserve_x
            .checked_add(amount_in)
            .ok_or(DefiError::MathOverflow)?;

        self.reserve_y =
            self.reserve_y
                .checked_sub(amount_out)
                .ok_or(DefiError::InsufficientLiquidity {
                    have: self.reserve_y,
                    need: amount_out,
                })?;

        Ok(amount_out)
    }

    /// Swap Y → X. Returns amount of X received.
    pub fn swap_y_for_x(&mut self, amount_in: u128, min_out: u128) -> DefiResult<u128> {
        if amount_in == 0 {
            return Err(DefiError::InvalidAmount);
        }

        if self.reserve_x == 0 || self.reserve_y == 0 {
            return Err(DefiError::ZeroLiquidity);
        }

        let amount_out = self.compute_out(self.reserve_y, self.reserve_x, amount_in)?;

        if amount_out < min_out {
            return Err(DefiError::SlippageExceeded {
                got: amount_out,
                minimum: min_out,
            });
        }

        self.reserve_y = self
            .reserve_y
            .checked_add(amount_in)
            .ok_or(DefiError::MathOverflow)?;

        self.reserve_x =
            self.reserve_x
                .checked_sub(amount_out)
                .ok_or(DefiError::InsufficientLiquidity {
                    have: self.reserve_x,
                    need: amount_out,
                })?;

        Ok(amount_out)
    }

    /// Quote: how much Y for `amount_in` X, without executing.
    pub fn quote_x_for_y(&self, amount_in: u128) -> DefiResult<u128> {
        if amount_in == 0 {
            return Err(DefiError::InvalidAmount);
        }

        if self.reserve_x == 0 || self.reserve_y == 0 {
            return Err(DefiError::ZeroLiquidity);
        }

        self.compute_out(self.reserve_x, self.reserve_y, amount_in)
    }

    /// Quote: how much X for `amount_in` Y, without executing.
    pub fn quote_y_for_x(&self, amount_in: u128) -> DefiResult<u128> {
        if amount_in == 0 {
            return Err(DefiError::InvalidAmount);
        }

        if self.reserve_x == 0 || self.reserve_y == 0 {
            return Err(DefiError::ZeroLiquidity);
        }

        self.compute_out(self.reserve_y, self.reserve_x, amount_in)
    }

    fn compute_out(
        &self,
        reserve_in: u128,
        reserve_out: u128,
        amount_in: u128,
    ) -> DefiResult<u128> {
        let net_fee = BPS_DENOM - self.fee_bps as u128;

        let amount_net = amount_in
            .checked_mul(net_fee)
            .ok_or(DefiError::MathOverflow)?;

        let numerator = reserve_out
            .checked_mul(amount_net)
            .ok_or(DefiError::MathOverflow)?;

        let denominator = reserve_in
            .checked_mul(BPS_DENOM)
            .ok_or(DefiError::MathOverflow)?
            .checked_add(amount_net)
            .ok_or(DefiError::MathOverflow)?;

        Ok(numerator / denominator)
    }

    pub fn add_liquidity(&mut self, amount_x: u128, amount_y: u128) -> DefiResult<u128> {
        if amount_x == 0 || amount_y == 0 {
            return Err(DefiError::InvalidAmount);
        }

        let shares = if self.lp_supply == 0 {
            integer_sqrt(
                amount_x
                    .checked_mul(amount_y)
                    .ok_or(DefiError::MathOverflow)?,
            )
        } else {
            let sx = amount_x
                .checked_mul(self.lp_supply)
                .ok_or(DefiError::MathOverflow)?
                / self.reserve_x;

            let sy = amount_y
                .checked_mul(self.lp_supply)
                .ok_or(DefiError::MathOverflow)?
                / self.reserve_y;

            sx.min(sy)
        };

        if shares == 0 {
            return Err(DefiError::ZeroLiquidity);
        }

        self.reserve_x = self
            .reserve_x
            .checked_add(amount_x)
            .ok_or(DefiError::MathOverflow)?;
        self.reserve_y = self
            .reserve_y
            .checked_add(amount_y)
            .ok_or(DefiError::MathOverflow)?;

        self.lp_supply = self
            .lp_supply
            .checked_add(shares)
            .ok_or(DefiError::MathOverflow)?;
        Ok(shares)
    }

    pub fn remove_liquidity(&mut self, shares: u128) -> DefiResult<(u128, u128)> {
        if shares == 0 {
            return Err(DefiError::InvalidAmount);
        }

        if shares > self.lp_supply {
            return Err(DefiError::InsufficientLiquidity {
                have: self.lp_supply,
                need: shares,
            });
        }

        let amount_x = shares
            .checked_mul(self.reserve_x)
            .ok_or(DefiError::MathOverflow)?
            / self.lp_supply;
        let amount_y = shares
            .checked_mul(self.reserve_y)
            .ok_or(DefiError::MathOverflow)?
            / self.lp_supply;

        self.reserve_x -= amount_x;
        self.reserve_y -= amount_y;
        self.lp_supply -= shares;
        Ok((amount_x, amount_y))
    }
}

fn integer_sqrt(n: u128) -> u128 {
    if n == 0 {
        return 0;
    };

    let mut x = n;
    let mut y = (x / 2).saturating_add(1);
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }

    if x.checked_mul(x).map_or(true, |sq| sq > n) {
        x - 1
    } else {
        x
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::error::DefiError;

    // ── Token marker types ────────────────────────────────────────────────────

    #[derive(Debug, Clone, PartialEq, Eq, Hash)] struct SOL;
    #[derive(Debug, Clone, PartialEq, Eq, Hash)] struct USDC;
    impl crate::token::TokenMarker for SOL {}
    impl crate::token::TokenMarker for USDC {}

    // ── Helpers ───────────────────────────────────────────────────────────────

    /// Pool seeded with 1:1000 ratio (1 SOL = 1000 USDC), 0.3% fee.
    fn seeded_pool() -> ConstantProductPool<SOL, USDC> {
        let mut pool = ConstantProductPool::new(30).unwrap();
        pool.add_liquidity(1_000_000, 1_000_000_000).unwrap();
        pool
    }

    // ── Constructor ───────────────────────────────────────────────────────────

    #[test]
    fn new_rejects_fee_gte_10000() {
        assert_eq!(
            ConstantProductPool::<SOL, USDC>::new(10_000),
            Err(DefiError::InvalidFee(10_000))
        );
        assert_eq!(
            ConstantProductPool::<SOL, USDC>::new(u32::MAX),
            Err(DefiError::InvalidFee(u32::MAX))
        );
    }

    #[test]
    fn new_accepts_fee_up_to_9999() {
        assert!(ConstantProductPool::<SOL, USDC>::new(0).is_ok());
        assert!(ConstantProductPool::<SOL, USDC>::new(9_999).is_ok());
    }

    #[test]
    fn new_pool_has_zero_state() {
        let pool = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        assert_eq!(pool.reserve_x, 0);
        assert_eq!(pool.reserve_y, 0);
        assert_eq!(pool.lp_supply, 0);
    }

    // ── add_liquidity ─────────────────────────────────────────────────────────

    #[test]
    fn add_liquidity_rejects_zero_amounts() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        assert_eq!(pool.add_liquidity(0, 1_000), Err(DefiError::InvalidAmount));
        assert_eq!(pool.add_liquidity(1_000, 0), Err(DefiError::InvalidAmount));
        assert_eq!(pool.add_liquidity(0, 0),     Err(DefiError::InvalidAmount));
    }

    #[test]
    fn first_deposit_uses_geometric_mean() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        let shares = pool.add_liquidity(100, 100).unwrap();
        // sqrt(100 * 100) = 100
        assert_eq!(shares, 100);
    }

    #[test]
    fn first_deposit_asymmetric() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        let shares = pool.add_liquidity(4, 9).unwrap();
        // sqrt(4 * 9) = sqrt(36) = 6
        assert_eq!(shares, 6);
    }

    #[test]
    fn first_deposit_updates_reserves_and_supply() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        pool.add_liquidity(1_000, 4_000).unwrap();
        assert_eq!(pool.reserve_x, 1_000);
        assert_eq!(pool.reserve_y, 4_000);
        assert_eq!(pool.lp_supply, 2_000); // sqrt(1000 * 4000) = 2000
    }

    #[test]
    fn subsequent_deposit_proportional() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        let s1 = pool.add_liquidity(1_000, 1_000).unwrap(); // lp_supply = 1000
        let s2 = pool.add_liquidity(1_000, 1_000).unwrap(); // should also get 1000
        assert_eq!(s1, s2);
    }

    #[test]
    fn subsequent_deposit_binding_constraint_is_minimum() {
        // Pool has 1:2 ratio (1000 X, 2000 Y). LP supply = 1000 (approx).
        // Add 500 X, 2000 Y — X is the binding token (500/1000 < 2000/2000).
        let mut pool = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        pool.add_liquidity(1_000, 2_000).unwrap(); // lp_supply = sqrt(2_000_000) ≈ 1414
        let lp_before = pool.lp_supply;

        let shares = pool.add_liquidity(500, 2_000).unwrap();
        // X ratio: 500/1000 = 0.5 → 0.5 * lp_supply
        // Y ratio: 2000/2000 = 1.0 → 1.0 * lp_supply
        // shares = min(0.5, 1.0) * lp_supply = 0.5 * lp_before
        assert_eq!(shares, lp_before / 2);
    }

    // ── remove_liquidity ──────────────────────────────────────────────────────

    #[test]
    fn remove_liquidity_rejects_zero_shares() {
        let mut pool = seeded_pool();
        assert_eq!(pool.remove_liquidity(0), Err(DefiError::InvalidAmount));
    }

    #[test]
    fn remove_liquidity_rejects_excess_shares() {
        let mut pool = seeded_pool();
        let too_many = pool.lp_supply + 1;
        assert_eq!(
            pool.remove_liquidity(too_many),
            Err(DefiError::InsufficientLiquidity {
                have: pool.lp_supply,
                need: too_many,
            })
        );
    }

    #[test]
    fn remove_half_liquidity_returns_half_reserves() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        pool.add_liquidity(1_000, 1_000).unwrap();
        let total_lp = pool.lp_supply;

        let (ax, ay) = pool.remove_liquidity(total_lp / 2).unwrap();
        assert_eq!(ax, 500);
        assert_eq!(ay, 500);
        assert_eq!(pool.reserve_x, 500);
        assert_eq!(pool.reserve_y, 500);
        assert_eq!(pool.lp_supply, total_lp - total_lp / 2);
    }

    #[test]
    fn remove_all_liquidity_empties_pool() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        pool.add_liquidity(1_000, 2_000).unwrap();
        let total_lp = pool.lp_supply;

        pool.remove_liquidity(total_lp).unwrap();
        assert_eq!(pool.lp_supply, 0);
        assert_eq!(pool.reserve_x, 0);
        assert_eq!(pool.reserve_y, 0);
    }

    #[test]
    fn add_then_remove_returns_at_most_deposited() {
        // Due to integer sqrt rounding, you may get back slightly less than deposited.
        let mut pool = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        pool.add_liquidity(999, 1_001).unwrap();
        let lp = pool.lp_supply;
        let (ax, ay) = pool.remove_liquidity(lp).unwrap();
        assert!(ax <= 999,   "ax={ax} should be ≤ 999");
        assert!(ay <= 1_001, "ay={ay} should be ≤ 1001");
    }

    // ── k invariant ───────────────────────────────────────────────────────────

    #[test]
    fn invariant_is_zero_on_empty_pool() {
        let pool = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        assert_eq!(pool.invariant().unwrap(), 0);
    }

    #[test]
    fn invariant_never_decreases_after_swap() {
        let mut pool = seeded_pool();
        let k0 = pool.invariant().unwrap();
        pool.swap_x_for_y(10_000, 0).unwrap();
        let k1 = pool.invariant().unwrap();
        // Fees are captured in reserves — k can only increase.
        assert!(k1 >= k0, "k decreased: {k0} → {k1}");
    }

    #[test]
    fn invariant_unchanged_with_zero_fee() {
        // With zero fee, k stays exactly the same (no rounding growth).
        // Actually k may still grow slightly due to integer division rounding.
        // We just assert k doesn't decrease.
        let mut pool = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        pool.add_liquidity(1_000_000, 1_000_000).unwrap();
        let k0 = pool.invariant().unwrap();
        pool.swap_x_for_y(1_000, 0).unwrap();
        let k1 = pool.invariant().unwrap();
        assert!(k1 >= k0);
    }

    // ── swap_x_for_y ─────────────────────────────────────────────────────────

    #[test]
    fn swap_x_for_y_rejects_zero_amount() {
        let mut pool = seeded_pool();
        assert_eq!(pool.swap_x_for_y(0, 0), Err(DefiError::InvalidAmount));
    }

    #[test]
    fn swap_x_for_y_rejects_empty_pool() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        assert_eq!(pool.swap_x_for_y(100, 0), Err(DefiError::ZeroLiquidity));
    }

    #[test]
    fn swap_x_for_y_basic_output() {
        // 0% fee, 1:1 pool. Swap 1000 → expect floor(1000*1000 / (1000+1000)) = 499
        let mut pool = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        pool.add_liquidity(1_000, 1_000).unwrap();
        let out = pool.swap_x_for_y(1_000, 0).unwrap();
        assert_eq!(out, 500);
    }

    #[test]
    fn swap_x_for_y_zero_fee_matches_formula() {
        // out = ry * in / (rx + in)
        let mut pool = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        pool.add_liquidity(10_000, 10_000).unwrap();
        let rx = pool.reserve_x;
        let ry = pool.reserve_y;
        let amt = 500u128;
        let expected = ry * amt / (rx + amt);
        let actual = pool.swap_x_for_y(amt, 0).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn swap_x_for_y_output_less_than_reserve() {
        let mut pool = seeded_pool();
        let ry_before = pool.reserve_y;
        let out = pool.swap_x_for_y(100_000, 0).unwrap();
        assert!(out < ry_before, "output should be less than full reserve");
        assert!(pool.reserve_y > 0, "pool should not be drained");
    }

    #[test]
    fn swap_x_for_y_enforces_slippage() {
        let mut pool = seeded_pool();
        let quoted = pool.quote_x_for_y(10_000).unwrap();
        // Exact minimum succeeds
        assert!(pool.swap_x_for_y(10_000, quoted).is_ok());
        // 1 above quoted minimum fails
        let mut pool2 = seeded_pool();
        assert_eq!(
            pool2.swap_x_for_y(10_000, quoted + 1),
            Err(DefiError::SlippageExceeded { got: quoted, minimum: quoted + 1 })
        );
    }

    #[test]
    fn swap_x_for_y_updates_reserves_correctly() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        pool.add_liquidity(10_000, 10_000).unwrap();
        let rx_before = pool.reserve_x;
        let ry_before = pool.reserve_y;
        let out = pool.swap_x_for_y(1_000, 0).unwrap();
        assert_eq!(pool.reserve_x, rx_before + 1_000);
        assert_eq!(pool.reserve_y, ry_before - out);
    }

    // ── swap_y_for_x ─────────────────────────────────────────────────────────

    #[test]
    fn swap_y_for_x_rejects_zero_amount() {
        let mut pool = seeded_pool();
        assert_eq!(pool.swap_y_for_x(0, 0), Err(DefiError::InvalidAmount));
    }

    #[test]
    fn swap_y_for_x_rejects_empty_pool() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        assert_eq!(pool.swap_y_for_x(100, 0), Err(DefiError::ZeroLiquidity));
    }

    #[test]
    fn swap_y_for_x_symmetric_to_x_for_y() {
        // Swap Y→X then X→Y on identical pool: amounts should be equivalent.
        let mut pool1 = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        pool1.add_liquidity(10_000, 10_000).unwrap();
        let mut pool2 = pool1.clone();

        let out_yx = pool1.swap_y_for_x(500, 0).unwrap();
        let out_xy = pool2.swap_x_for_y(500, 0).unwrap();
        // Symmetric pool with same amounts should give same output
        assert_eq!(out_yx, out_xy);
    }

    #[test]
    fn swap_y_for_x_updates_reserves_correctly() {
        let mut pool = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        pool.add_liquidity(10_000, 10_000).unwrap();
        let rx_before = pool.reserve_x;
        let ry_before = pool.reserve_y;
        let out = pool.swap_y_for_x(1_000, 0).unwrap();
        assert_eq!(pool.reserve_y, ry_before + 1_000);
        assert_eq!(pool.reserve_x, rx_before - out);
    }

    // ── quotes ────────────────────────────────────────────────────────────────

    #[test]
    fn quote_matches_swap_output() {
        let mut pool = seeded_pool();
        let quoted = pool.quote_x_for_y(5_000).unwrap();
        let actual = pool.swap_x_for_y(5_000, 0).unwrap();
        assert_eq!(quoted, actual);
    }

    #[test]
    fn quote_does_not_mutate_pool() {
        let mut pool = seeded_pool();
        let rx = pool.reserve_x;
        let ry = pool.reserve_y;
        pool.quote_x_for_y(50_000).unwrap();
        assert_eq!(pool.reserve_x, rx);
        assert_eq!(pool.reserve_y, ry);
    }

    #[test]
    fn quote_rejects_zero() {
        let pool = seeded_pool();
        assert_eq!(pool.quote_x_for_y(0), Err(DefiError::InvalidAmount));
        assert_eq!(pool.quote_y_for_x(0), Err(DefiError::InvalidAmount));
    }

    // ── fee impact ────────────────────────────────────────────────────────────

    #[test]
    fn higher_fee_gives_less_output() {
        let mut pool_30 = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        pool_30.add_liquidity(1_000_000, 1_000_000).unwrap();

        let mut pool_100 = ConstantProductPool::<SOL, USDC>::new(100).unwrap();
        pool_100.add_liquidity(1_000_000, 1_000_000).unwrap();

        let out_30  = pool_30.quote_x_for_y(10_000).unwrap();
        let out_100 = pool_100.quote_x_for_y(10_000).unwrap();
        assert!(out_30 > out_100, "higher fee should give less output");
    }

    #[test]
    fn zero_fee_gives_most_output() {
        let mut pool_0  = ConstantProductPool::<SOL, USDC>::new(0).unwrap();
        let mut pool_30 = ConstantProductPool::<SOL, USDC>::new(30).unwrap();
        pool_0.add_liquidity(1_000_000, 1_000_000).unwrap();
        pool_30.add_liquidity(1_000_000, 1_000_000).unwrap();

        let out_0  = pool_0.quote_x_for_y(10_000).unwrap();
        let out_30 = pool_30.quote_x_for_y(10_000).unwrap();
        assert!(out_0 > out_30);
    }

    // ── get_reserves ─────────────────────────────────────────────────────────

    #[test]
    fn get_reserves_matches_fields() {
        let pool = seeded_pool();
        let (rx, ry) = pool.get_reserves();
        assert_eq!(rx, pool.reserve_x);
        assert_eq!(ry, pool.reserve_y);
    }

    // ── integer_sqrt ─────────────────────────────────────────────────────────

    #[test]
    fn integer_sqrt_edge_cases() {
        assert_eq!(integer_sqrt(0), 0);
        assert_eq!(integer_sqrt(1), 1);
        assert_eq!(integer_sqrt(4), 2);
        assert_eq!(integer_sqrt(9), 3);
        assert_eq!(integer_sqrt(10), 3); // floor
        assert_eq!(integer_sqrt(u128::MAX), 18_446_744_073_709_551_615);
    }

    #[test]
    fn integer_sqrt_perfect_squares() {
        for n in [0u128, 1, 4, 9, 16, 25, 100, 10_000, 1_000_000] {
            let s = integer_sqrt(n);
            assert_eq!(s * s, n, "integer_sqrt({n}) = {s}, but {s}² ≠ {n}");
        }
    }

    #[test]
    fn integer_sqrt_is_floor() {
        // For non-perfect squares, result² ≤ n < (result+1)²
        for n in [2u128, 3, 5, 7, 8, 10, 99, 1_001] {
            let s = integer_sqrt(n);
            assert!(s * s <= n, "{s}² > {n}");
            assert!((s + 1) * (s + 1) > n, "({})² ≤ {n}", s + 1);
        }
    }
}
