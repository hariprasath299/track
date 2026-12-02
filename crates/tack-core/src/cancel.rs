//! A flag that tells a running agent to stop.
//!
//! This module exists so that a front end (Ctrl+C in a terminal) can interrupt
//! the loop while it is waiting on the model or on a tool. It is a thin wrapper
//! around a tokio watch channel holding one boolean.

use tokio::sync::watch;

/// A cancellation flag. Clones share the same flag.
#[derive(Debug, Clone)]
pub struct CancelToken {
    flag: watch::Sender<bool>,
}

impl CancelToken {
    /// A token that is not yet cancelled.
    pub fn new() -> Self {
        Self {
            flag: watch::Sender::new(false),
        }
    }

    /// Requests cancellation. Calling it again has no further effect.
    pub fn cancel(&self) {
        self.flag.send_replace(true);
    }

    /// True once [`cancel`](Self::cancel) has been called.
    pub fn is_cancelled(&self) -> bool {
        *self.flag.borrow()
    }

    /// Waits until the token is cancelled. Returns at once if it already is.
    pub async fn cancelled(&self) {
        let mut flag = self.flag.subscribe();
        // `wait_for` fails only when every sender is gone, and `self` holds one.
        let _ = flag.wait_for(|cancelled| *cancelled).await;
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}
