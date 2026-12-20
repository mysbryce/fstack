//! Waits for a runtime call that runs on a thread of its own (`backend::Answer`), without blocking the UI.

use crate::backend::Answer;
use gpui_kit::*;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

/// Calls `then` on the view with the answer once it is there. The view is checked every 20 ms, off GPUI's own timer, so
/// the runtime's threads never wake a GPUI task.
pub fn on_answer<V: 'static, T: Send + 'static>(
    answer: Answer<T>,
    window: &mut Window,
    cx: &mut Context<V>,
    then: impl FnOnce(&mut V, T, &mut Window, &mut Context<V>) + 'static,
) {
    cx.spawn_in(window, async move |this, cx| {
        loop {
            match answer.poll() {
                Ok(done) => {
                    this.update_in(cx, |view, window, cx| then(view, done, window, cx)).ok();
                    return;
                }
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
            }
        }
    })
    .detach();
}
