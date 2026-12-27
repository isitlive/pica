use rune::Waker;

use super::{ComputedLineDiff, compute_line_diff};
use crate::async_slot::TaskSlot;

/// Latest-wins off-thread diff worker backed by [`TaskSlot`].
#[derive(Default)]
pub(crate) struct BackgroundDiffWorker {
    slot: TaskSlot<(String, ComputedLineDiff)>,
}

impl BackgroundDiffWorker {
    /// Installs the UI runtime waker so completed diffs trigger `poll()`.
    pub(crate) fn install_waker(&mut self, waker: Waker) {
        self.slot.install_waker(waker);
    }

    /// Submits a diff job off the UI thread, superseding any older in-flight job.
    pub(crate) fn request(
        &mut self,
        path: String,
        before: String,
        after: String,
        context_lines: usize,
    ) -> u64 {
        self.slot
            .start("pica-diff-compute", move || {
                let diff = compute_line_diff(&before, &after, context_lines);
                (path, diff)
            })
            .unwrap_or_else(|_| self.slot.generation())
    }

    /// Ignore an unfinished diff when the viewer is closed or replaced.
    pub(super) fn cancel(&mut self) {
        self.slot.cancel();
    }

    /// Polls for the latest completed diff matching the active generation.
    pub(crate) fn take_latest(&mut self) -> Option<(String, ComputedLineDiff)> {
        self.slot.poll()
    }
}
