use crate::context::LatrContext;

/// Type alias for span names. `&'static str` is used for efficiency and simplicity.
/// See `SpanRecord` documentation for details.
pub type SpanName = &'static str;

// ----- SpanRecord -------------------------------------------------------------------------------------------------------

/// A completed span measurement.
///
/// A `SpanRecord` captures the start and end timestamps of a span that has finished.
///
/// All timestamps are **monotonic** and expressed as **nanoseconds since an arbitrary epoch**
/// chosen by the clock instance that produced them. The absolute values are not meaningful on
/// their own—only **differences** (durations) and **relative ordering** are.
///
/// ## Span names: `&'static str` (why not `String`?)
/// Span names are stored as `&'static str` to keep span recording **allocation-free** and
/// **predictable** on hot paths:
/// - **No heap allocation:** recording spans should not allocate memory or format strings.
/// - **Cheap to copy:** a `&'static str` is just a pointer + length; moving it across threads is trivial.
/// - **Stable identity:** static strings are ideal keys for aggregation (hashing/grouping by name).
///
/// The trade-off is that names must be known ahead of time (typically string literals).
/// If dynamic names are ever needed, consider an interning layer or an owned/borrowed hybrid
/// (e.g., `Cow<'static, str>`), but that adds overhead and complexity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpanRecord {
    /// Name of the span being measured.
    name: SpanName,
    /// Start timestamp when the span began, in nanoseconds since the clock's epoch.
    start_ns: u64,
    /// End timestamp when the span ended, in nanoseconds since the clock's epoch.
    ///
    /// Guaranteed to be **greater than or equal to** `start_ns`. It may be equal on coarse clocks
    /// or extremely short spans.
    end_ns: u64,
}

impl SpanRecord {
    /// Creates a new completed `SpanRecord`.
    ///
    /// # Arguments
    /// - `name`: The span name (typically a static label).
    /// - `start_ns`: Start timestamp in nanoseconds since the clock's epoch.
    /// - `end_ns`: End timestamp in nanoseconds since the clock's epoch.
    ///
    /// # Panics
    /// Panics if `end_ns < start_ns`.
    #[inline]
    pub fn new(name: SpanName, start_ns: u64, end_ns: u64) -> Self {
        assert!(end_ns >= start_ns, "end_ns cannot be less than start_ns");
        Self {
            name,
            start_ns,
            end_ns,
        }
    }

    /// Returns the span name. Read-only.
    #[inline(always)]
    pub fn name(&self) -> SpanName {
        self.name
    }

    /// Returns the start time of the span. Read-only.
    #[inline(always)]
    pub fn start_ns(&self) -> u64 {
        self.start_ns
    }

    /// Returns the end time of the span. Read-only.
    #[inline(always)]
    pub fn end_ns(&self) -> u64 {
        self.end_ns
    }

    /// Returns the span duration in nanoseconds (`end_ns - start_ns`).
    ///
    /// This uses saturating subtraction defensively; with the type invariant (`end_ns >= start_ns`)
    /// it is equivalent to a normal subtraction.
    #[inline(always)]
    pub fn length_ns(&self) -> u64 {
        self.end_ns.saturating_sub(self.start_ns)
    }
}

// ----- SpanGuard --------------------------------------------------------------------------------------------------------

/// RAII span guard: records a start timestamp on creation and submits a [`SpanRecord`]
/// when finished or dropped.
///
/// ## Completion
/// - Dropping the guard completes the span automatically.
/// - Calling [`SpanGuard::finish`] completes it early and **consumes the guard**, preventing
///   further use.
///
/// ## Notes
/// - Timestamps are monotonic and only comparable within the same clock instance.
/// - `finish` is effectively idempotent: the internal `Drop` path will not submit twice.
pub struct SpanGuard<'a, C, S>
where
    C: crate::clock::Clock,
    S: crate::sink::Sink,
{
    name: SpanName,
    start_ns: u64,
    active: bool,
    context: &'a LatrContext<C, S>,
}

impl<'a, C, S> SpanGuard<'a, C, S>
where
    C: crate::clock::Clock,
    S: crate::sink::Sink,
{
    /// Creates a new active `SpanGuard`, recording the start time.
    #[inline(always)]
    pub fn new(name: SpanName, context: &'a LatrContext<C, S>) -> Self {
        let start_ns = context.now_ns();
        Self {
            name,
            start_ns,
            active: true,
            context,
        }
    }

    /// Finishes the span early and submits the recorded span to the sink.
    ///
    /// This method **consumes** the guard so the span cannot accidentally be used after completion.
    /// The guard will still be dropped after this method returns, but it will not submit again.
    #[inline(always)]
    pub fn end(mut self) {
        self.end_internal();
        // `self` is dropped after returning; `active` has been cleared so Drop is a no-op.
    }

    /// Internal method to end the span if still active. Idempotent (no-op if already ended).
    #[inline(always)]
    fn end_internal(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        self.context.submit_span(self.make_record());
    }

    #[inline(always)]
    fn make_record(&self) -> SpanRecord {
        let end_ns = self.context.now_ns();
        SpanRecord::new(self.name, self.start_ns, end_ns)
    }
}

impl<'a, C, S> Drop for SpanGuard<'a, C, S>
where
    C: crate::clock::Clock,
    S: crate::sink::Sink,
{
    #[inline]
    fn drop(&mut self) {
        self.end_internal();
    }
}

// ----- Tests ------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeClock, TestSink};

    type TestLatrContext = LatrContext<FakeClock, TestSink>;

    fn new_context(current_ns: u64) -> TestLatrContext {
        let clock = FakeClock::new(current_ns);
        let sink = TestSink::new();
        TestLatrContext::new(clock, sink)
    }

    // ----- SpanRecord Tests ----------------------------------

    #[test]
    fn test_span_record_creation() {
        let record = SpanRecord::new("test_span", 1000, 2000);
        assert_eq!(record.name(), "test_span");
        assert_eq!(record.start_ns(), 1000);
        assert_eq!(record.end_ns(), 2000);
        assert_eq!(record.length_ns(), 1000);
    }

    #[test]
    fn test_span_record_zero_duration() {
        let record = SpanRecord::new("instant_span", 5000, 5000);
        assert_eq!(record.length_ns(), 0);
    }

    #[test]
    #[should_panic(expected = "end_ns cannot be less than start_ns")]
    fn test_span_record_invalid_timestamps() {
        SpanRecord::new("invalid_span", 2000, 1000);
    }

    #[test]
    fn test_span_record_large_duration() {
        let start = 0;
        let end = u64::MAX / 2;
        let record = SpanRecord::new("long_span", start, end);
        assert_eq!(record.length_ns(), end - start);
    }

    #[test]
    fn test_span_record_accessor_methods() {
        let record = SpanRecord::new("accessor_test", 100, 300);

        // Test all accessor methods
        assert_eq!(record.name(), "accessor_test");
        assert_eq!(record.start_ns(), 100);
        assert_eq!(record.end_ns(), 300);
        assert_eq!(record.length_ns(), 200);
    }

    // ----- SpanGuard Tests -----------------------------------

    #[test]
    fn test_span_guard_auto_drop() {
        let ctx = new_context(1000);

        {
            let _guard = SpanGuard::new("auto_drop_span", &ctx);
            ctx.clock().advance(500);
        } // Guard drops here

        assert_eq!(ctx.sink().span_count(), 1);
        let spans = ctx.sink().spans();
        assert_eq!(spans[0].name(), "auto_drop_span");
        assert_eq!(spans[0].start_ns(), 1000);
        assert_eq!(spans[0].end_ns(), 1500);
        assert_eq!(spans[0].length_ns(), 500);
    }

    #[test]
    fn test_span_guard_manual_finish() {
        let ctx: TestLatrContext = new_context(2000);

        let guard = SpanGuard::new("manual_finish_span", &ctx);
        ctx.clock().advance(250);
        guard.end();

        assert_eq!(ctx.sink().span_count(), 1);
        let spans = ctx.sink().spans();
        assert_eq!(spans[0].name(), "manual_finish_span");
        assert_eq!(spans[0].length_ns(), 250);
    }

    #[test]
    fn test_span_guard_finish_prevents_double_submit() {
        let ctx: TestLatrContext = new_context(3000);

        {
            let guard = SpanGuard::new("no_double_submit", &ctx);
            ctx.clock().advance(100);
            guard.end(); // Explicit finish
            ctx.clock().advance(100);
        } // Drop happens here but should not submit again

        assert_eq!(ctx.sink().span_count(), 1);
        let spans = ctx.sink().spans();
        assert_eq!(spans[0].length_ns(), 100); // Only first duration recorded
    }

    #[test]
    fn test_multiple_spans_sequential() {
        let ctx: TestLatrContext = new_context(0);

        {
            let _guard1 = SpanGuard::new("span1", &ctx);
            ctx.clock().advance(100);
        }

        {
            let _guard2 = SpanGuard::new("span2", &ctx);
            ctx.clock().advance(200);
        }

        {
            let _guard3 = SpanGuard::new("span3", &ctx);
            ctx.clock().advance(300);
        }

        assert_eq!(ctx.sink().span_count(), 3);
        let spans = ctx.sink().spans();
        assert_eq!(spans[0].name(), "span1");
        assert_eq!(spans[0].length_ns(), 100);
        assert_eq!(spans[1].name(), "span2");
        assert_eq!(spans[1].length_ns(), 200);
        assert_eq!(spans[2].name(), "span3");
        assert_eq!(spans[2].length_ns(), 300);
    }

    #[test]
    fn test_nested_spans() {
        let ctx: TestLatrContext = new_context(0);

        {
            let _outer = SpanGuard::new("outer", &ctx);
            ctx.clock().advance(50);

            {
                let _inner = SpanGuard::new("inner", &ctx);
                ctx.clock().advance(25);
            } // Inner drops first

            ctx.clock().advance(25);
        } // Outer drops second

        assert_eq!(ctx.sink().span_count(), 2);
        let spans = ctx.sink().spans();
        assert_eq!(spans[0].name(), "inner");
        assert_eq!(spans[0].length_ns(), 25);
        assert_eq!(spans[1].name(), "outer");
        assert_eq!(spans[1].length_ns(), 100);
    }

    #[test]
    fn test_span_guard_zero_duration() {
        let ctx: TestLatrContext = new_context(5000);

        {
            let _guard = SpanGuard::new("instant", &ctx);
            // No time advance
        }

        assert_eq!(ctx.sink().span_count(), 1);
        let spans = ctx.sink().spans();
        assert_eq!(spans[0].length_ns(), 0);
    }

    #[test]
    fn test_span_names_are_static() {
        // This test verifies that span names work as expected with static strings
        const SPAN_NAME: &'static str = "static_name";

        let record = SpanRecord::new(SPAN_NAME, 0, 100);
        assert_eq!(record.name(), SPAN_NAME);
        assert_eq!(record.name(), "static_name");
    }

    #[test]
    fn test_clock_monotonicity_assumption() {
        let ctx: TestLatrContext = new_context(0);

        let guard = SpanGuard::new("monotonic_test", &ctx);

        // Simulate clock moving forward
        ctx.clock().set(2000);
        guard.end();

        let spans = ctx.sink().spans();
        assert!(spans[0].end_ns() >= spans[0].start_ns());
    }

    #[test]
    fn test_span_record_saturating_sub_behavior() {
        // While the constructor prevents this, test the saturating_sub behavior directly
        // by examining what would happen if we could construct an invalid record
        let valid_record = SpanRecord::new("test", 100, 200);
        assert_eq!(valid_record.length_ns(), 100);

        // Verify saturating behavior is correct for valid inputs
        let zero_duration = SpanRecord::new("zero", 500, 500);
        assert_eq!(zero_duration.length_ns(), 0);
    }
}
