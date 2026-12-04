//! Pings to xdg_wm_base clients and the unresponsive flag they produce.

use std::cell::RefCell;
use std::time::Duration;

use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::shell::xdg::{ShellClient, ToplevelSurface};
use smithay::wayland::shell::PingError;

use crate::niri::State;
use crate::utils::get_monotonic_time;
use crate::window::Mapped;

/// How often the focused client is pinged.
pub const PING_INTERVAL: Duration = Duration::from_secs(2);

/// How long a ping may stay unanswered before the client counts as unresponsive.
pub const PING_TIMEOUT: Duration = Duration::from_secs(5);

/// Ping bookkeeping for one client. All times come from the monotonic clock.
#[derive(Debug, Default)]
pub struct PingState {
    pending_since: Option<Duration>,
    last_sent: Option<Duration>,
    unresponsive: bool,
}

impl PingState {
    /// Whether a new ping should go out: none is pending and the last one is old enough.
    pub fn due(&self, now: Duration) -> bool {
        self.pending_since.is_none()
            && self
                .last_sent
                .is_none_or(|sent| now.saturating_sub(sent) >= PING_INTERVAL)
    }

    /// Records a ping sent at `now`.
    pub fn sent(&mut self, now: Duration) {
        self.pending_since = Some(now);
        self.last_sent = Some(now);
    }

    /// Records a pong. Returns whether the unresponsive flag changed.
    pub fn pong(&mut self) -> bool {
        self.pending_since = None;
        std::mem::take(&mut self.unresponsive)
    }

    /// Sets the flag if the pending ping is too old. Returns whether the flag changed.
    pub fn check(&mut self, now: Duration) -> bool {
        let timed_out = self
            .pending_since
            .is_some_and(|since| now.saturating_sub(since) >= PING_TIMEOUT);
        let changed = timed_out && !self.unresponsive;
        self.unresponsive |= timed_out;
        changed
    }

    pub fn is_unresponsive(&self) -> bool {
        self.unresponsive
    }

    /// Starts the pending ping's timeout over from `now`, for a client that cannot answer while
    /// it is not shown. The flag stays as it was.
    pub fn hold(&mut self, now: Duration) {
        if self.pending_since.is_some() {
            self.pending_since = Some(now);
        }
    }

    /// Like [`hold`](Self::hold), and clears the flag: for a client that was suspended, whose
    /// silence was not its own.
    pub fn restart(&mut self, now: Duration) {
        self.hold(now);
        self.unresponsive = false;
    }
}

/// Runs `f` on the client's ping state. `None` if the client is dead.
fn with_state<T>(client: &ShellClient, f: impl FnOnce(&mut PingState) -> T) -> Option<T> {
    client
        .with_data(|data| {
            data.insert_if_missing(|| RefCell::new(PingState::default()));
            let state = data.get::<RefCell<PingState>>().unwrap();
            f(&mut state.borrow_mut())
        })
        .ok()
}

/// Sends a ping to the client and starts timing it.
///
/// If one is already pending, its older start time stays.
pub fn ping(client: &ShellClient, now: Duration) {
    match client.send_ping(SERIAL_COUNTER.next_serial()) {
        Ok(()) => {
            with_state(client, |state| state.sent(now));
        }
        // The older ping keeps its start time.
        Err(PingError::PingAlreadyPending(_)) => (),
        Err(PingError::DeadSurface) => (),
    }
}

/// Records a pong from the client. Returns whether the unresponsive flag changed.
pub fn pong(client: &ShellClient) -> bool {
    with_state(client, |state| state.pong()).unwrap_or(false)
}

/// Marks the client unresponsive if its ping went unanswered too long. Returns whether the flag
/// changed.
pub fn check(client: &ShellClient, now: Duration) -> bool {
    with_state(client, |state| state.check(now)).unwrap_or(false)
}

/// Whether the toplevel's client has not answered a ping for [`PING_TIMEOUT`].
pub fn is_unresponsive(toplevel: &ToplevelSurface) -> bool {
    with_state(&toplevel.client(), |state| state.is_unresponsive()).unwrap_or(false)
}

/// Restarts the timeout of the toplevel's client and clears its flag (see
/// [`PingState::restart`]).
pub fn restart(toplevel: &ToplevelSurface, now: Duration) {
    with_state(&toplevel.client(), |state| state.restart(now));
}

/// Asks the window to close and pings its client, whether or not a ping is due, so a hung client
/// that cannot close shows up as unresponsive even when it is not focused. A suspended window's
/// client is not pinged.
pub fn request_close(mapped: &Mapped) {
    mapped.toplevel().send_close();
    if !mapped.is_suspended() {
        ping(&mapped.toplevel().client(), get_monotonic_time());
    }
}

impl State {
    /// Pings the focused window's client when a ping is due, then flags every client whose ping
    /// has gone unanswered for [`PING_TIMEOUT`].
    ///
    /// While the monitors are off, the session is inactive or locked, windows get no frame
    /// callbacks, so a client waiting for one cannot read its ping: no ping goes out, pending ones
    /// do not age and flags stay as they are.
    ///
    /// The IPC refresh at the end of the event loop iteration reports any flag change.
    pub fn ping_tick(&mut self, now: Duration) {
        let hidden =
            !self.niri.monitors_active || !self.backend.is_active() || self.niri.is_locked();
        let layout = &self.niri.layout;
        let windows = || {
            layout
                .windows()
                .map(|(_, mapped)| mapped)
                .chain(layout.minimized_windows_with_descendants())
        };

        if hidden {
            for mapped in windows() {
                with_state(&mapped.toplevel().client(), |state| state.hold(now));
            }
            return;
        }

        if let Some(mapped) = layout.focus().filter(|mapped| !mapped.is_suspended()) {
            let client = mapped.toplevel().client();
            if with_state(&client, |state| state.due(now)).unwrap_or(false) {
                ping(&client, now);
            }
        }

        for mapped in windows() {
            check(&mapped.toplevel().client(), now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn first_ping_is_due_at_once() {
        assert!(PingState::default().due(ms(0)));
    }

    #[test]
    fn next_ping_is_due_after_2s() {
        let mut state = PingState::default();
        state.sent(ms(0));
        state.pong();
        assert!(!state.due(ms(1999)));
        assert!(state.due(ms(2000)));
    }

    #[test]
    fn no_ping_while_one_is_pending() {
        let mut state = PingState::default();
        state.sent(ms(0));
        assert!(!state.due(ms(10_000)));
    }

    #[test]
    fn unanswered_for_5s_is_unresponsive() {
        let mut state = PingState::default();
        state.sent(ms(0));
        assert!(!state.check(ms(4999)));
        assert!(!state.is_unresponsive());
        assert!(state.check(ms(5000)));
        assert!(state.is_unresponsive());
        assert!(!state.check(ms(6000)));
        assert!(state.is_unresponsive());
    }

    #[test]
    fn pong_clears_the_flag() {
        let mut state = PingState::default();
        state.sent(ms(0));
        state.check(ms(5000));
        assert!(state.pong());
        assert!(!state.is_unresponsive());
    }

    #[test]
    fn pong_without_flag_reports_no_change() {
        let mut state = PingState::default();
        state.sent(ms(0));
        assert!(!state.pong());
        assert!(!state.is_unresponsive());
    }
}
