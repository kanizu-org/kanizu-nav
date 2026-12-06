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
    /// Calls that have started waiting for the worker to be quiet.
    #[cfg(test)]
    quiet_waits: u32,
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
        #[cfg(test)]
        self.update(|c| c.quiet_waits += 1);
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::thread;

    use super::Gate;

    /// Suspending and cancelling return only once the batch being submitted
    /// has finished. The worker is held inside `submit` until the caller is
    /// seen waiting, so the order is fixed, with no sleep: a `wait_quiet`
    /// that returned at once would report the batch unfinished.
    #[test]
    fn suspending_and_cancelling_wait_for_the_batch_being_submitted() {
        type Stop = fn(&Gate);
        let stops: [(&str, Stop); 2] = [("set_suspended(true)", |gate| gate.set_suspended(true)), ("cancel", Gate::cancel)];
        for (name, stop) in stops {
            let gate = Arc::new(Gate::new(false));
            let finished = Arc::new(AtomicBool::new(false));
            let (entered_tx, entered) = mpsc::channel();
            let (release, release_rx) = mpsc::channel::<()>();
            let worker = thread::spawn({
                let (gate, finished) = (gate.clone(), finished.clone());
                move || {
                    gate.submit(|| {
                        entered_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        finished.store(true, Ordering::SeqCst);
                    })
                }
            });
            entered.recv().unwrap();

            let (returned_tx, returned) = mpsc::channel();
            let stopper = thread::spawn({
                let (gate, finished) = (gate.clone(), finished.clone());
                move || {
                    stop(&gate);
                    returned_tx.send(finished.load(Ordering::SeqCst)).unwrap();
                }
            });
            // Until the stopper waits, or returns early.
            while gate.lock().quiet_waits == 0 {
                if let Ok(batch_finished) = returned.try_recv() {
                    assert!(batch_finished, "{name} returned while the worker was still submitting");
                }
                thread::yield_now();
            }
            assert!(returned.try_recv().is_err(), "{name} returned while the worker was still submitting");
            release.send(()).unwrap();
            assert!(returned.recv().unwrap(), "{name} returned before the batch had finished");
            stopper.join().unwrap();
            assert!(worker.join().unwrap(), "{name}: the batch was submitted");
            assert_eq!(gate.batches(), 1);
        }
    }
}
