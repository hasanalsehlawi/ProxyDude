use crate::flow::BODY_LIMIT;
use http_body_util::combinators::BoxBody;
use hudsucker::{
    Body, Error,
    hyper::body::{Body as HttpBody, Bytes, Frame, SizeHint},
};
use std::{
    pin::Pin,
    task::{Context, Poll},
};

type Done = Box<dyn FnOnce(Vec<u8>, usize, Option<String>) + Send + Sync>;

/// Passes a body through while keeping its first `BODY_LIMIT` bytes.
struct Tee {
    inner: Body,
    kept: Vec<u8>,
    size: usize,
    done: Option<Done>,
}

impl Tee {
    fn finish(&mut self, error: Option<String>) {
        if let Some(done) = self.done.take() {
            self.kept.shrink_to_fit(); // growth can leave up to half unused
            done(std::mem::take(&mut self.kept), self.size, error);
        }
    }
}

impl HttpBody for Tee {
    type Data = Bytes;
    type Error = Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Error>>> {
        let poll = Pin::new(&mut self.inner).poll_frame(cx);
        match &poll {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    let room = BODY_LIMIT.saturating_sub(self.kept.len()).min(data.len());
                    self.kept.extend_from_slice(&data[..room]);
                    self.size += data.len();
                }
                if self.inner.is_end_stream() {
                    self.finish(None);
                }
            }
            Poll::Ready(Some(Err(e))) => {
                let message = e.to_string();
                self.finish(Some(message));
            }
            Poll::Ready(None) => self.finish(None),
            Poll::Pending => {}
        }
        poll
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for Tee {
    fn drop(&mut self) {
        let truncated = self.inner.size_hint().exact().is_some_and(|left| left > 0);
        self.finish(truncated.then(|| "connection closed".into()));
    }
}

pub fn tee(
    inner: Body,
    done: impl FnOnce(Vec<u8>, usize, Option<String>) + Send + Sync + 'static,
) -> Body {
    let tee = Tee {
        inner,
        kept: Vec::new(),
        size: 0,
        done: Some(Box::new(done)),
    };
    Body::from(BoxBody::new(tee))
}
