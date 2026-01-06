/// A monotonic time source that returns timestamps as **nanoseconds since an arbitrary epoch**.
///
/// This trait is for **measuring elapsed time** and **ordering events** (profiling, latency spans,
/// timeouts, etc.). The returned value is *not* wall-clock time and must never be interpreted as a
/// calendar timestamp.
///
/// The “epoch” (the zero-point) is defined by the concrete clock implementation—commonly “when this
/// clock instance was created”. As a result, values are only meaningful when compared against other
/// values from the **same clock instance**.
///
/// ## Guarantees
/// - **Monotonic (per instance):** successive calls on the same instance must never go backwards.
/// - **Arbitrary origin:** the epoch is unspecified and intentionally not stable across instances.
/// - **Nanosecond unit:** results are expressed in nanoseconds, even if the underlying source has
///   coarser resolution.
///
/// ## Overflow
/// The return type is `u64`. At nanosecond resolution it wraps only after ~584 years, so overflow is
/// irrelevant for typical program lifetimes.
pub trait Clock: Send + Sync + 'static {
    /// Returns a monotonic timestamp in nanoseconds since this clock's epoch.
    ///
    /// The absolute value has no standalone meaning; use it only by **subtracting** two timestamps
    /// obtained from the **same** clock instance (or by comparing their ordering).
    fn now_ns(&self) -> u64;
}

// ----- StdClock ---------------------------------------------------------------------------------------------------------

/// A [`Clock`] implementation backed by [`std::time::Instant`].
///
/// The epoch is captured when the clock is constructed via [`StdClock::new`]. Each call returns the
/// elapsed duration since that epoch, expressed in nanoseconds.
///
/// ## When to use
/// Use this clock when you want a dependable, portable monotonic source with no extra dependencies.
///
/// ## Notes
/// `std::time::Instant` is monotonic and unrelated to wall-clock time (it cannot be converted to a
/// date/time).
pub struct StdClock {
    /// Reference instant that defines this clock's epoch.
    origin: std::time::Instant,
}

impl StdClock {
    /// Creates a new monotonic clock whose epoch is "now" (at construction time).
    #[inline]
    fn new() -> Self {
        Self {
            origin: std::time::Instant::now(),
        }
    }
}

impl Clock for StdClock {
    /// Returns the elapsed time since this clock was created, in nanoseconds.
    ///
    /// `Instant::elapsed()` yields a `Duration` with platform-dependent resolution; we expose the
    /// result in nanoseconds for a uniform interface.
    #[inline(always)]
    fn now_ns(&self) -> u64 {
        // `as_nanos()` returns `u128`; we store `u64` for compactness.
        // Wraparound is not a practical concern for normal program lifetimes.
        self.origin.elapsed().as_nanos() as u64
    }
}

// ----- QuantaClock ------------------------------------------------------------------------------------------------------

#[cfg(feature = "quanta-clock")]
/// A [`Clock`] implementation backed by the [`quanta`](https://crates.io/crates/quanta) crate.
///
/// On supported platforms, `quanta` can provide very fast timestamp reads by leveraging hardware
/// counters. The epoch is captured at construction time.
///
/// ## Availability
/// This type is only available when the `quanta-clock` feature is enabled.
///
/// ## Caveats
/// - Behavior, accuracy, and performance depend on platform support and `quanta` configuration.
/// - As with all implementations, timestamps are only comparable within the same instance.
pub struct QuantaClock {
    /// Underlying quanta clock instance used to read timestamps.
    clock: quanta::Clock,
    /// Reference instant that defines this clock's epoch.
    origin: quanta::Instant,
}

#[cfg(feature = "quanta-clock")]
impl QuantaClock {
    /// Creates a new `QuantaClock` whose epoch is captured at construction time.
    #[inline]
    fn new() -> Self {
        let clock = quanta::Clock::new();
        Self {
            origin: clock.now(),
            clock,
        }
    }
}

#[cfg(feature = "quanta-clock")]
impl Clock for QuantaClock {
    /// Returns the elapsed time since this clock was created, in nanoseconds.
    #[inline(always)]
    fn now_ns(&self) -> u64 {
        // Duration math is done in `u128` internally; we expose `u64` for compactness.
        self.clock.now().duration_since(self.origin).as_nanos() as u64
    }
}

// ----- Default clock selection ------------------------------------------------------------------------------------------

// Select the default clock at compile time.
// - With `quanta-clock`: use `QuantaClock`.
// - Otherwise: fall back to `StdClock`.

/// The default monotonic clock type chosen at compile time.
#[cfg(feature = "quanta-clock")]
pub type DefaultClock = QuantaClock;

/// The default monotonic clock type chosen at compile time.
#[cfg(not(feature = "quanta-clock"))]
pub type DefaultClock = StdClock;

/// Constructs the compile-time selected default clock.
///
/// This is a tiny convenience wrapper so call sites can simply do:
/// `let clock = new_clock();`
#[inline]
pub fn new_clock() -> DefaultClock {
    DefaultClock::new()
}

// ----- Tests ------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::any::TypeId;
    use std::time::Duration;

    /// Assert `now_ns()` is monotonic (non-decreasing) across many reads.
    fn assert_monotonic_non_decreasing<C: Clock>(clock: &C, iters: usize) {
        let mut prev = clock.now_ns();
        for _ in 0..iters {
            let cur = clock.now_ns();
            assert!(cur >= prev, "clock went backwards: prev={prev}, cur={cur}");
            prev = cur;
        }
    }

    /// Wait (bounded) until the clock advances at least once.
    ///
    /// Many monotonic clocks can return the same value on back-to-back reads due to
    /// underlying resolution, so we allow equality and only require an eventual increase.
    fn assert_eventually_increases<C: Clock>(clock: &C, max_wait: Duration) {
        let start = clock.now_ns();
        let deadline = std::time::Instant::now() + max_wait;

        while std::time::Instant::now() < deadline {
            let cur = clock.now_ns();
            if cur > start {
                return;
            }
            // Yield a little; avoids burning CPU and helps on coarse timers.
            std::thread::sleep(Duration::from_micros(10));
        }

        panic!(
            "clock did not advance within {:?} (start={})",
            max_wait, start
        );
    }

    #[test]
    fn std_clock_is_monotonic() {
        let c = StdClock::new();
        assert_monotonic_non_decreasing(&c, 50_000);
    }

    #[test]
    fn std_clock_eventually_advances() {
        let c = StdClock::new();
        assert_eventually_increases(&c, Duration::from_millis(20));
    }

    #[test]
    fn new_clock_type_matches_feature_selection() {
        // This verifies the compile-time selection logic without relying on runtime behavior.
        #[cfg(feature = "quanta-clock")]
        {
            assert_eq!(
                TypeId::of::<DefaultClock>(),
                TypeId::of::<QuantaClock>(),
                "DefaultClock should alias QuantaClock when feature `quanta-clock` is enabled"
            );
        }

        #[cfg(not(feature = "quanta-clock"))]
        {
            assert_eq!(
                TypeId::of::<DefaultClock>(),
                TypeId::of::<StdClock>(),
                "DefaultClock should alias StdClock when feature `quanta-clock` is NOT enabled"
            );
        }
    }

    // --- Quanta-specific tests ---------------------------------------------------------------

    #[cfg(feature = "quanta-clock")]
    #[test]
    fn quanta_clock_is_monotonic() {
        let c = QuantaClock::new();
        assert_monotonic_non_decreasing(&c, 50_000);
    }

    #[cfg(feature = "quanta-clock")]
    #[test]
    fn quanta_clock_eventually_advances() {
        let c = QuantaClock::new();
        assert_eventually_increases(&c, Duration::from_millis(20));
    }
}
