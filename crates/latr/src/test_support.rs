use std::sync::{Arc, Mutex};
use crate::span::SpanRecord;

// ----- Mock Clock ----------------------------------------

/// Mock clock that returns configurable timestamps
#[derive(Clone)]
pub(crate) struct FakeClock {
    current_ns: Arc<Mutex<u64>>,
}

impl FakeClock {
    pub(crate) fn new(initial_ns: u64) -> Self {
        Self {
            current_ns: Arc::new(Mutex::new(initial_ns)),
        }
    }

    pub(crate) fn advance(&self, delta_ns: u64) {
        *self.current_ns.lock().unwrap() += delta_ns;
    }

    pub(crate) fn set(&self, ns: u64) {
        *self.current_ns.lock().unwrap() = ns;
    }
}

impl crate::clock::Clock for FakeClock {
    fn now_ns(&self) -> u64 {
        *self.current_ns.lock().unwrap()
    }
}

// ----- Mock Sink -----------------------------------------

/// Mock sink that captures submitted spans
#[derive(Clone)]
pub(crate) struct TestSink {
    spans: Arc<Mutex<Vec<SpanRecord>>>,
}

impl TestSink {
    pub(crate) fn new() -> Self {
        Self {
            spans: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(crate) fn spans(&self) -> Vec<SpanRecord> {
        self.spans.lock().unwrap().clone()
    }

    pub(crate) fn span_count(&self) -> usize {
        self.spans.lock().unwrap().len()
    }
}

impl crate::sink::Sink for TestSink {
    fn submit_span(&self, record: SpanRecord) {
        self.spans.lock().unwrap().push(record);
    }
}
