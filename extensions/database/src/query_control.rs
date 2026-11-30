use std::cell::RefCell;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::rc::Rc;
use std::task::{Poll, Waker};

use codeyard_extension::prelude::{Error, Result};

#[derive(Clone, Debug, Default)]
pub(crate) struct QueryControl(Rc<RefCell<State>>);

#[derive(Debug, Default)]
struct State {
    cancelled: bool,
    waker: Option<Waker>,
}

impl QueryControl {
    pub(crate) fn cancel(&self) {
        let mut state = self.0.borrow_mut();
        state.cancelled = true;
        let waker = state.waker.take();
        drop(state);
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub(crate) async fn run<T>(self, operation: impl Future<Output = Result<T>>) -> Result<T> {
        let mut operation = pin!(operation);
        poll_fn(|context| {
            {
                let mut state = self.0.borrow_mut();
                if state.cancelled {
                    return Poll::Ready(Err(Error::Cancelled));
                }
                state.waker = Some(context.waker().clone());
            }
            operation.as_mut().poll(context)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::pending;
    use std::task::Context;

    #[test]
    fn cancellation_finishes_a_pending_query() {
        let cancel = QueryControl::default();
        let mut work = pin!(cancel.clone().run(pending::<Result<()>>()));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(work.as_mut().poll(&mut cx).is_pending());
        cancel.cancel();
        assert_eq!(work.as_mut().poll(&mut cx), Poll::Ready(Err(Error::Cancelled)));
    }
}
