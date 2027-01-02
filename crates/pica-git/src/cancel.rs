//! Cooperative cancellation of a running git process.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use crate::lock::lock_or_recover;

static NEXT_WAITER_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Default)]
struct CancelInner {
    cancelled: AtomicBool,
    waiters: Mutex<Vec<(u64, mpsc::Sender<()>)>>,
}

/// A shared flag that stops a git operation. Clones observe the same flag.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<CancelInner>);

/// Removes a registered wakeup sender when dropped.
pub(crate) struct CancelSubscription {
    inner: Arc<CancelInner>,
    id: u64,
}

impl Drop for CancelSubscription {
    fn drop(&mut self) {
        let mut waiters = lock_or_recover(&self.inner.waiters);
        waiters.retain(|(id, _)| *id != self.id);
    }
}

impl CancelToken {
    /// A token that has not been cancelled.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks every operation holding this token to stop; the running git
    /// process (and anything it spawned, such as ssh) is killed.
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        let waiters = {
            let mut guard = lock_or_recover(&self.0.waiters);
            std::mem::take(&mut *guard)
        };
        for (_, sender) in waiters {
            let _ = sender.send(());
        }
    }

    /// Whether [`CancelToken::cancel`] was called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    /// Registers `sender` to be notified immediately when [`Self::cancel`] is
    /// called (or right away if already cancelled).
    pub(crate) fn subscribe(&self, sender: mpsc::Sender<()>) -> CancelSubscription {
        let id = NEXT_WAITER_ID.fetch_add(1, Ordering::Relaxed);
        let mut waiters = lock_or_recover(&self.0.waiters);
        if self.0.cancelled.load(Ordering::Acquire) {
            let _ = sender.send(());
        } else {
            waiters.push((id, sender));
        }
        CancelSubscription {
            inner: Arc::clone(&self.0),
            id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_share_one_flag() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!clone.is_cancelled());
        token.cancel();
        assert!(clone.is_cancelled());
    }

    #[test]
    fn subscribe_wakes_on_cancel_and_when_already_cancelled() {
        let token = CancelToken::new();
        let (tx, rx) = mpsc::channel();
        let _sub = token.subscribe(tx);
        assert!(rx.try_recv().is_err());
        token.cancel();
        assert!(rx.try_recv().is_ok());

        let (tx2, rx2) = mpsc::channel();
        let _sub2 = token.subscribe(tx2);
        assert!(rx2.try_recv().is_ok());
    }
}
