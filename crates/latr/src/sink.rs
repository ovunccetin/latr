use crate::span::SpanRecord;

pub trait Sink: Send + Sync + 'static {
    fn submit_span(&self, span: SpanRecord);
}