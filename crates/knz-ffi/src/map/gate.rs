//! What the map thread and its mesh worker share: the worker submits GPU
//! work only between the map's suspensions, and stops for good once
//! cancelled. A map that suspends, detaches or drops waits here until the
//! worker is not submitting, then for the GPU, so the host's guarantee —
//! nothing on the GPU, nothing more submitted — holds when it returns.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

#[derive(Default)]
struct Control {
    suspended: bool,
    cancelled: bool,
    /// Around one batch's upload and submit, and nothing else.
    submitting: bool,
    /// The worker returned, by any way.
    done: bool,
    /// Batches submitted.
    #[cfg(test)]
    batches: u32,
}

#[derive(Default)]
pub(crate) struct Gate {
    control: Mutex<Control>,
    changed: Condvar,
}

impl Gate {
    pub(crate) fn new(suspended: bool) -> Self {
        Self { control: Mutex::new(Control { suspended, ..Control::default() }), changed: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut Control)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }

    /// Runs `submit` once the map is not suspended, on the worker; `false`,
    /// without running it, once the map has cancelled the build.
    pub(crate) fn submit(&self, submit: impl FnOnce()) -> bool {
        let mut control = self.changed.wait_while(self.lock(), |c| c.suspended && !c.cancelled).unwrap_or_else(PoisonError::into_inner);
        if control.cancelled {
            return false;
        }
        control.submitting = true;
        drop(control);
        /// Ends the submit, however `submit` leaves.
        struct Submitted<'a>(&'a Gate);
        impl Drop for Submitted<'_> {
            fn drop(&mut self) {
                self.0.update(|c| {
                    c.submitting = false;
                    #[cfg(test)]
                    {
                        c.batches += 1;
                    }
                });
            }
        }
        let _submitted = Submitted(self);
        submit();
        true
    }

    /// Marks the worker done when the returned guard drops, however the worker leaves.
    pub(crate) fn finish_on_drop(&self) -> impl Drop + '_ {
        struct Done<'a>(&'a Gate);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.update(|c| {
                    c.submitting = false;
                    c.done = true;
                });
            }
        }
        Done(self)
    }

    /// Parks the worker before its next submit, or lets it go on. Suspending
    /// returns once the worker submits nothing more.
    pub(crate) fn set_suspended(&self, suspended: bool) {
        self.update(|c| c.suspended = suspended);
        if suspended {
            self.wait_quiet();
        }
    }

    /// Stops the worker for good; returns once it submits nothing more.
    pub(crate) fn cancel(&self) {
        self.update(|c| c.cancelled = true);
        self.wait_quiet();
    }

    fn wait_quiet(&self) {
        drop(self.changed.wait_while(self.lock(), |c| c.submitting && !c.done).unwrap_or_else(PoisonError::into_inner));
    }

    #[cfg(test)]
    pub(crate) fn batches(&self) -> u32 {
        self.lock().batches
    }

    #[cfg(test)]
    pub(crate) fn is_done(&self) -> bool {
        self.lock().done
    }

    /// Waits up to `timeout` for the worker to return; whether it has.
    #[cfg(test)]
    pub(crate) fn wait_done(&self, timeout: std::time::Duration) -> bool {
        self.changed.wait_timeout_while(self.lock(), timeout, |c| !c.done).unwrap_or_else(PoisonError::into_inner).0.done
    }
}
