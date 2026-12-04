//! The session veil: one black layer over every output that hides sleep, wake and startup.
//!
//! A pure state machine driven by monotonic time. The compositor draws [`Veil::alpha`] as one
//! black element above everything on every output, the session lock included. After a wake it
//! holds black until every output has completed a page flip, waits a margin, and fades all of
//! them in together. Caps make sure it never leaves the session black.

use std::collections::HashSet;
use std::time::Duration;

use crate::animation::Curve;

/// `curveStandard` from Celestina's tokens.
pub const CURVE_STANDARD: (f64, f64, f64, f64) = (0.22, 0.25, 0.0, 1.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VeilConfig {
    /// `false`: the veil is never drawn and every call is a no-op.
    pub enabled: bool,
    /// Wait after the last output became ready, before fading in.
    pub margin: Duration,
    /// Fade in whatever is ready this long after entering `Waiting`.
    pub wait_timeout: Duration,
    /// The longest `Black` lasts without a wake or `VeilIn`.
    pub black_cap: Duration,
    /// At startup, the longest wait for the shell once the outputs are ready.
    pub startup_cap: Duration,
    /// Fade to black (`motion.slow`).
    pub out: Duration,
    /// Fade in (`motion.ceiling`).
    pub into: Duration,
}

impl Default for VeilConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            margin: Duration::from_millis(300),
            wait_timeout: Duration::from_secs(6),
            black_cap: Duration::from_secs(8),
            startup_cap: Duration::from_secs(3),
            out: Duration::from_millis(350),
            into: Duration::from_millis(500),
        }
    }
}

impl VeilConfig {
    /// Reduced motion: both fades become cuts. The synchronized wait stays.
    pub fn with_reduced_motion(mut self, reduced: bool) -> Self {
        if reduced {
            self.out = Duration::ZERO;
            self.into = Duration::ZERO;
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum VeilPhase {
    Clear,
    FadingOut {
        start: Duration,
    },
    Black {
        since: Duration,
    },
    Waiting {
        since: Duration,
        /// Outputs that completed a page flip since entering `Waiting`.
        ready: HashSet<String>,
        shell_ready: bool,
        /// Startup also waits for the shell's `VeilIn`, up to `startup_cap`.
        startup: bool,
    },
    FadingIn {
        start: Duration,
    },
}

#[derive(Debug)]
pub struct Veil {
    config: VeilConfig,
    phase: VeilPhase,
    /// When the last output became ready in the current `Waiting`.
    last_ready: Option<Duration>,
    curve: Curve,
}

impl Veil {
    pub fn new(config: VeilConfig, now: Duration) -> Self {
        let phase = if config.enabled {
            VeilPhase::Waiting {
                since: now,
                ready: HashSet::new(),
                shell_ready: false,
                startup: true,
            }
        } else {
            VeilPhase::Clear
        };
        let (x1, y1, x2, y2) = CURVE_STANDARD;
        Self {
            config,
            phase,
            last_ready: None,
            curve: Curve::from(niri_config::animations::Curve::CubicBezier(x1, y1, x2, y2)),
        }
    }

    pub fn phase(&self) -> &VeilPhase {
        &self.phase
    }

    pub fn config(&self) -> VeilConfig {
        self.config
    }

    /// Takes a new configuration. Disabling clears the veil at once.
    pub fn set_config(&mut self, config: VeilConfig) {
        self.config = config;
        if !config.enabled {
            self.clear();
        }
    }

    /// Drops the veil at once, with no fade.
    pub fn clear(&mut self) {
        self.phase = VeilPhase::Clear;
        self.last_ready = None;
    }

    /// `VeilOut`: fade to black and stay. Black and fading out stay as they are.
    pub fn fade_out(&mut self, now: Duration) {
        if !self.config.enabled {
            return;
        }
        match self.phase {
            VeilPhase::Clear => self.phase = VeilPhase::FadingOut { start: now },
            VeilPhase::FadingIn { .. } => {
                // Turn back from the alpha on screen: the fade out starts at the point of its
                // curve that has this alpha.
                let done = self.curve_progress_at(f64::from(self.alpha(now)));
                let start = now.saturating_sub(self.config.out.mul_f64(done));
                self.phase = VeilPhase::FadingOut { start };
            }
            VeilPhase::Waiting { .. } => {
                // Already black: hold it, and stop waiting for a wake that is not coming.
                self.phase = VeilPhase::Black { since: now };
                self.last_ready = None;
            }
            VeilPhase::FadingOut { .. } | VeilPhase::Black { .. } => (),
        }
    }

    /// logind `PrepareForSleep(true)`: the same as [`Veil::fade_out`], so a fade the shell
    /// already asked for is never restarted.
    pub fn sleep(&mut self, now: Duration) {
        self.fade_out(now);
    }

    /// Resume, session activation, monitors powered back on: hold black until every output
    /// flips again. A startup wait stays a startup wait.
    pub fn wake(&mut self, now: Duration) {
        if !self.config.enabled {
            return;
        }
        let (startup, shell_ready) = match self.phase {
            VeilPhase::Waiting {
                startup: true,
                shell_ready,
                ..
            } => (true, shell_ready),
            _ => (false, false),
        };
        self.phase = VeilPhase::Waiting {
            since: now,
            ready: HashSet::new(),
            shell_ready,
            startup,
        };
        self.last_ready = None;
    }

    /// An output completed a page flip. Returns whether it became ready just now.
    pub fn output_ready(&mut self, name: &str, now: Duration) -> bool {
        if let VeilPhase::Waiting { ready, .. } = &mut self.phase {
            if !ready.contains(name) {
                ready.insert(name.to_owned());
                self.last_ready = Some(now);
                return true;
            }
        }
        false
    }

    /// An output went away: a flip it made no longer counts if one by the same name comes back.
    pub fn output_removed(&mut self, name: &str) {
        if let VeilPhase::Waiting { ready, .. } = &mut self.phase {
            ready.remove(name);
        }
    }

    /// The shell's word at startup: its bar is on every output.
    pub fn shell_ready(&mut self) {
        if let VeilPhase::Waiting { shell_ready, .. } = &mut self.phase {
            *shell_ready = true;
        }
    }

    /// `VeilIn` outside a startup wait: fade in now.
    pub fn fade_in_now(&mut self, now: Duration) {
        match self.phase {
            VeilPhase::Clear | VeilPhase::FadingIn { .. } => (),
            VeilPhase::FadingOut { .. } => {
                // Fading in, alpha is 1 - y(p): start at the p that gives the alpha on screen.
                let done = self.curve_progress_at(1. - f64::from(self.alpha(now)));
                let start = now.saturating_sub(self.config.into.mul_f64(done));
                self.phase = VeilPhase::FadingIn { start };
            }
            VeilPhase::Black { .. } | VeilPhase::Waiting { .. } => {
                self.phase = VeilPhase::FadingIn { start: now };
            }
        }
        self.last_ready = None;
    }

    /// The linear progress at which the curve reaches `y`. The curve rises monotonically from 0
    /// to 1, so a bisection finds it.
    fn curve_progress_at(&self, y: f64) -> f64 {
        let (mut lo, mut hi) = (0., 1.);
        for _ in 0..32 {
            let mid = (lo + hi) / 2.;
            if self.curve.y(mid) < y {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) / 2.
    }

    /// Whether this is the startup wait, where `VeilIn` is the shell's ready signal.
    pub fn is_startup_wait(&self) -> bool {
        matches!(self.phase, VeilPhase::Waiting { startup: true, .. })
    }

    /// Moves the phase on to `now`. `outputs` are the outputs to wait for. Returns whether the
    /// phase changed or a fade is running, either way the outputs need a redraw.
    pub fn advance(&mut self, now: Duration, outputs: &[String]) -> bool {
        let animating = self.is_animating();
        let mut changed = false;
        // Zero-length fades (reduced motion) pass through in one call.
        while self.step(now, outputs) {
            changed = true;
        }
        changed || animating
    }

    fn step(&mut self, now: Duration, outputs: &[String]) -> bool {
        let c = self.config;
        let next = match &self.phase {
            VeilPhase::Clear => None,
            VeilPhase::FadingOut { start } => {
                let end = *start + c.out;
                (now >= end).then_some(VeilPhase::Black { since: end })
            }
            VeilPhase::Black { since } => {
                (now >= *since + c.black_cap).then_some(VeilPhase::FadingIn { start: now })
            }
            VeilPhase::Waiting { .. } => self
                .waiting_deadline(outputs)
                .filter(|due| now >= *due)
                .map(|_| VeilPhase::FadingIn { start: now }),
            VeilPhase::FadingIn { start } => (now >= *start + c.into).then_some(VeilPhase::Clear),
        };
        match next {
            Some(phase) => {
                self.phase = phase;
                self.last_ready = None;
                true
            }
            None => false,
        }
    }

    /// When `Waiting` lets go, with the outputs as they are now; `None` in any other phase.
    fn waiting_deadline(&self, outputs: &[String]) -> Option<Duration> {
        let VeilPhase::Waiting {
            since,
            ready,
            shell_ready,
            startup,
        } = &self.phase
        else {
            return None;
        };
        let c = self.config;
        let timeout = *since + c.wait_timeout;
        if !outputs.iter().all(|name| ready.contains(name)) {
            return Some(timeout);
        }
        let all_ready = self.last_ready.unwrap_or(*since);
        let mut due = all_ready + c.margin;
        if *startup && !*shell_ready {
            due = due.max(all_ready + c.startup_cap);
        }
        Some(due.min(timeout))
    }

    /// The next moment `advance` would change the phase without any other call, for a timer.
    /// `None` while fading (redraws drive it) and while clear.
    pub fn next_deadline(&self, outputs: &[String]) -> Option<Duration> {
        match &self.phase {
            VeilPhase::Black { since } => Some(*since + self.config.black_cap),
            VeilPhase::Waiting { .. } => self.waiting_deadline(outputs),
            VeilPhase::Clear | VeilPhase::FadingOut { .. } | VeilPhase::FadingIn { .. } => None,
        }
    }

    pub fn is_animating(&self) -> bool {
        matches!(
            self.phase,
            VeilPhase::FadingOut { .. } | VeilPhase::FadingIn { .. }
        )
    }

    /// Opacity of the black: 0 clear, 1 black.
    pub fn alpha(&self, now: Duration) -> f32 {
        let c = self.config;
        let a = match self.phase {
            VeilPhase::Clear => 0.,
            VeilPhase::Black { .. } | VeilPhase::Waiting { .. } => 1.,
            VeilPhase::FadingOut { start } => self.curve.y(progress(now, start, c.out)),
            VeilPhase::FadingIn { start } => 1. - self.curve.y(progress(now, start, c.into)),
        };
        a.clamp(0., 1.) as f32
    }
}

/// Linear progress of a fade of `length` that began at `start`, from 0 to 1.
fn progress(now: Duration, start: Duration, length: Duration) -> f64 {
    if length.is_zero() {
        return 1.;
    }
    (now.saturating_sub(start).as_secs_f64() / length.as_secs_f64()).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const DP1: &str = "DP-1";
    const DP2: &str = "DP-2";
    const HDMI: &str = "HDMI-A-1";

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn outputs(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    /// A veil that has finished its startup fade. `Clear` holds no time, so a test may start
    /// counting from zero again.
    fn clear_veil() -> Veil {
        let mut veil = Veil::new(VeilConfig::default(), Duration::ZERO);
        veil.fade_in_now(Duration::ZERO);
        veil.advance(VeilConfig::default().into, &[]);
        assert!(matches!(veil.phase(), VeilPhase::Clear));
        veil
    }

    #[test]
    fn defaults_are_the_tokens() {
        let c = VeilConfig::default();
        assert!(c.enabled);
        assert_eq!(c.margin, ms(300));
        assert_eq!(c.wait_timeout, ms(6000));
        assert_eq!(c.black_cap, ms(8000));
        assert_eq!(c.startup_cap, ms(3000));
        assert_eq!(c.out, ms(350));
        assert_eq!(c.into, ms(500));
    }

    #[test]
    fn starts_waiting_for_startup() {
        let veil = Veil::new(VeilConfig::default(), ms(5));
        match veil.phase() {
            VeilPhase::Waiting {
                since,
                ready,
                shell_ready,
                startup,
            } => {
                assert_eq!(*since, ms(5));
                assert!(ready.is_empty());
                assert!(!shell_ready);
                assert!(startup);
            }
            other => panic!("not waiting: {other:?}"),
        }
        assert_eq!(veil.alpha(ms(5)), 1.);
    }

    #[test]
    fn fade_out_reaches_black_in_350ms() {
        let mut veil = clear_veil();
        assert_eq!(veil.alpha(ms(0)), 0.);
        veil.fade_out(ms(0));
        assert!(matches!(veil.phase(), VeilPhase::FadingOut { .. }));
        let mid = veil.alpha(ms(175));
        assert!(mid > 0. && mid < 1., "mid alpha {mid}");
        assert!(veil.advance(ms(200), &[]));
        assert!(matches!(veil.phase(), VeilPhase::FadingOut { .. }));
        assert_eq!(veil.alpha(ms(350)), 1.);
        veil.advance(ms(350), &[]);
        assert!(matches!(veil.phase(), VeilPhase::Black { .. }));
        assert_eq!(veil.alpha(ms(351)), 1.);
    }

    #[test]
    fn eased_with_curve_standard() {
        let mut veil = clear_veil();
        veil.fade_out(ms(0));
        // curveStandard (0.22, 0.25, 0, 1) is well ahead of linear at the middle.
        assert!(veil.alpha(ms(175)) > 0.7, "{}", veil.alpha(ms(175)));
    }

    #[test]
    fn a_second_fade_out_while_black_is_a_no_op() {
        let mut veil = clear_veil();
        veil.fade_out(ms(0));
        veil.advance(ms(400), &[]);
        veil.fade_out(ms(1000));
        assert!(matches!(veil.phase(), VeilPhase::Black { since } if *since == ms(350)));
    }

    #[test]
    fn sleep_does_not_restart_a_fade_in_progress() {
        let mut veil = clear_veil();
        veil.fade_out(ms(100));
        veil.sleep(ms(200));
        assert_eq!(veil.alpha(ms(450)), 1.);
    }

    #[test]
    fn black_lifts_after_cap() {
        let mut veil = clear_veil();
        veil.fade_out(ms(0));
        veil.advance(ms(350), &[]);
        assert!(!veil.advance(ms(8000), &[]));
        assert!(matches!(veil.phase(), VeilPhase::Black { .. }));
        assert!(veil.advance(ms(8350), &[]));
        assert!(matches!(veil.phase(), VeilPhase::FadingIn { .. }));
        veil.advance(ms(8850), &[]);
        assert!(matches!(veil.phase(), VeilPhase::Clear));
    }

    #[test]
    fn black_cap_counts_from_black() {
        let mut veil = clear_veil();
        veil.fade_out(ms(0));
        veil.advance(ms(350), &[]);
        assert_eq!(veil.next_deadline(&[]), Some(ms(8350)));
    }

    #[test]
    fn waiting_waits_for_every_output_then_margin() {
        let all = outputs(&[DP1, DP2, HDMI]);
        let mut veil = clear_veil();
        veil.wake(ms(0));
        veil.output_ready(DP1, ms(900));
        veil.advance(ms(900), &all);
        veil.output_ready(DP2, ms(1600));
        veil.advance(ms(1600), &all);
        veil.output_ready(HDMI, ms(3200));
        veil.advance(ms(3200), &all);
        assert_eq!(veil.next_deadline(&all), Some(ms(3500)));
        veil.advance(ms(3400), &all);
        assert!(matches!(veil.phase(), VeilPhase::Waiting { .. }));
        assert_eq!(veil.alpha(ms(3400)), 1.);
        assert!(veil.advance(ms(3500), &all));
        assert!(matches!(veil.phase(), VeilPhase::FadingIn { start } if *start == ms(3500)));
        assert_eq!(veil.alpha(ms(4000)), 0.);
        veil.advance(ms(4000), &all);
        assert!(matches!(veil.phase(), VeilPhase::Clear));
    }

    #[test]
    fn a_flip_before_the_wake_does_not_count() {
        let all = outputs(&[DP1]);
        let mut veil = clear_veil();
        veil.wake(ms(0));
        veil.output_ready(DP1, ms(100));
        veil.wake(ms(200));
        veil.advance(ms(600), &all);
        assert!(matches!(veil.phase(), VeilPhase::Waiting { .. }));
    }

    #[test]
    fn waiting_times_out() {
        let all = outputs(&[DP1, DP2]);
        let mut veil = clear_veil();
        veil.wake(ms(0));
        veil.output_ready(DP1, ms(500));
        veil.advance(ms(5999), &all);
        assert!(matches!(veil.phase(), VeilPhase::Waiting { .. }));
        assert_eq!(veil.next_deadline(&all), Some(ms(6000)));
        assert!(veil.advance(ms(6000), &all));
        assert!(matches!(veil.phase(), VeilPhase::FadingIn { .. }));
    }

    #[test]
    fn unplugged_output_is_not_waited_for() {
        let mut veil = clear_veil();
        veil.wake(ms(0));
        veil.output_ready(DP1, ms(500));
        veil.advance(ms(1000), &outputs(&[DP1, DP2]));
        assert!(matches!(veil.phase(), VeilPhase::Waiting { .. }));
        // DP-2 goes away.
        assert!(veil.advance(ms(1100), &outputs(&[DP1])));
        assert!(matches!(veil.phase(), VeilPhase::FadingIn { .. }));
    }

    #[test]
    fn no_outputs_still_waits_the_margin() {
        let mut veil = clear_veil();
        veil.wake(ms(0));
        veil.advance(ms(100), &[]);
        assert!(matches!(veil.phase(), VeilPhase::Waiting { .. }));
        veil.advance(ms(300), &[]);
        assert!(matches!(veil.phase(), VeilPhase::FadingIn { .. }));
    }

    #[test]
    fn startup_waits_for_shell_or_cap() {
        let all = outputs(&[DP1]);

        // With the shell's word: margin after the outputs, then fade.
        let mut veil = Veil::new(VeilConfig::default(), ms(0));
        veil.output_ready(DP1, ms(1000));
        veil.advance(ms(1500), &all);
        assert!(matches!(veil.phase(), VeilPhase::Waiting { .. }));
        veil.shell_ready();
        assert!(veil.advance(ms(2000), &all));
        assert!(matches!(veil.phase(), VeilPhase::FadingIn { .. }));

        // The shell's word before the outputs are ready waits for them.
        let mut veil = Veil::new(VeilConfig::default(), ms(0));
        veil.shell_ready();
        veil.advance(ms(200), &all);
        assert!(matches!(veil.phase(), VeilPhase::Waiting { .. }));
        veil.output_ready(DP1, ms(1000));
        veil.advance(ms(1300), &all);
        assert!(matches!(veil.phase(), VeilPhase::FadingIn { .. }));

        // Without it: 3 s after the outputs are ready.
        let mut veil = Veil::new(VeilConfig::default(), ms(0));
        veil.output_ready(DP1, ms(1000));
        assert_eq!(veil.next_deadline(&all), Some(ms(4000)));
        veil.advance(ms(3999), &all);
        assert!(matches!(veil.phase(), VeilPhase::Waiting { .. }));
        veil.advance(ms(4000), &all);
        assert!(matches!(veil.phase(), VeilPhase::FadingIn { .. }));

        // The wait timeout still bounds it.
        let mut veil = Veil::new(VeilConfig::default(), ms(0));
        veil.output_ready(DP1, ms(5000));
        veil.advance(ms(6000), &all);
        assert!(matches!(veil.phase(), VeilPhase::FadingIn { .. }));
    }

    #[test]
    fn wake_during_startup_keeps_waiting_for_the_shell() {
        let all = outputs(&[DP1]);
        let mut veil = Veil::new(VeilConfig::default(), ms(0));
        veil.wake(ms(100));
        veil.output_ready(DP1, ms(200));
        veil.advance(ms(600), &all);
        assert!(matches!(
            veil.phase(),
            VeilPhase::Waiting { startup: true, .. }
        ));
    }

    #[test]
    fn veil_in_fades_now() {
        for setup in [
            |v: &mut Veil| v.fade_out(ms(0)),
            |v: &mut Veil| {
                v.fade_out(ms(0));
                v.advance(ms(350), &[]);
            },
            |v: &mut Veil| v.wake(ms(0)),
        ] {
            let mut veil = clear_veil();
            setup(&mut veil);
            veil.fade_in_now(ms(400));
            assert!(matches!(veil.phase(), VeilPhase::FadingIn { start } if *start == ms(400)));
            veil.advance(ms(900), &[]);
            assert!(matches!(veil.phase(), VeilPhase::Clear));
        }
    }

    #[test]
    fn veil_in_on_a_clear_veil_is_a_no_op() {
        let mut veil = clear_veil();
        veil.fade_in_now(ms(10));
        assert!(matches!(veil.phase(), VeilPhase::Clear));
    }

    #[test]
    fn fade_out_during_fade_in_turns_back_without_a_jump_to_black() {
        let mut veil = clear_veil();
        veil.wake(ms(0));
        veil.fade_in_now(ms(0));
        veil.fade_out(ms(250));
        assert!(matches!(veil.phase(), VeilPhase::FadingOut { .. }));
        assert!(veil.alpha(ms(250)) < 1.);
        assert_eq!(veil.alpha(ms(250 + 350)), 1.);
    }

    #[test]
    fn turning_a_fade_back_keeps_alpha_continuous() {
        // Start a second in, so a turned-back start is never before zero.
        let t0 = 1000;
        for at in [50, 125, 250, 375, 450] {
            let at = t0 + at;
            let mut veil = clear_veil();
            veil.wake(ms(t0));
            veil.fade_in_now(ms(t0));
            let before = veil.alpha(ms(at));
            veil.fade_out(ms(at));
            let after = veil.alpha(ms(at));
            assert!(
                (before - after).abs() < 0.005,
                "fade in turned back at {at} ms: {before} -> {after}"
            );
            // And it still goes on to black within one fade out.
            assert_eq!(veil.alpha(ms(at + 350)), 1.);
        }
        for at in [35, 90, 175, 260, 315] {
            let at = t0 + at;
            let mut veil = clear_veil();
            veil.fade_out(ms(t0));
            let before = veil.alpha(ms(at));
            veil.fade_in_now(ms(at));
            let after = veil.alpha(ms(at));
            assert!(
                (before - after).abs() < 0.005,
                "fade out turned back at {at} ms: {before} -> {after}"
            );
            assert_eq!(veil.alpha(ms(at + 500)), 0.);
        }
    }

    #[test]
    fn a_removed_output_forgets_its_flip() {
        let all = outputs(&[DP1, DP2]);
        let mut veil = clear_veil();
        veil.wake(ms(0));
        veil.output_ready(DP1, ms(100));
        veil.output_ready(DP2, ms(200));
        veil.output_removed(DP2);
        // DP-2 comes back under the same name: its old flip does not count.
        veil.advance(ms(1000), &all);
        assert!(matches!(veil.phase(), VeilPhase::Waiting { .. }));
        veil.output_ready(DP2, ms(1000));
        veil.advance(ms(1300), &all);
        assert!(matches!(veil.phase(), VeilPhase::FadingIn { .. }));
    }

    #[test]
    fn fade_out_while_waiting_holds_black() {
        let mut veil = clear_veil();
        veil.wake(ms(0));
        veil.fade_out(ms(100));
        assert!(matches!(veil.phase(), VeilPhase::Black { since } if *since == ms(100)));
    }

    #[test]
    fn lock_does_not_touch_veil() {
        // The veil has no lock hook: whatever the lock does, only these calls move it. A black
        // veil stays black across any number of advances before its cap.
        let mut veil = clear_veil();
        veil.fade_out(ms(0));
        for t in (350..8350).step_by(500) {
            veil.advance(ms(t), &outputs(&[DP1]));
            assert!(matches!(veil.phase(), VeilPhase::Black { .. }), "t = {t}");
            assert_eq!(veil.alpha(ms(t)), 1.);
        }
    }

    #[test]
    fn is_animating_only_while_fading() {
        let mut veil = clear_veil();
        assert!(!veil.is_animating());
        veil.fade_out(ms(0));
        assert!(veil.is_animating());
        veil.advance(ms(350), &[]);
        assert!(!veil.is_animating());
        veil.fade_in_now(ms(400));
        assert!(veil.is_animating());
    }

    #[test]
    fn disabled_veil_is_always_clear() {
        let config = VeilConfig {
            enabled: false,
            ..VeilConfig::default()
        };
        let mut veil = Veil::new(config, ms(0));
        assert!(matches!(veil.phase(), VeilPhase::Clear));
        veil.fade_out(ms(0));
        veil.sleep(ms(10));
        veil.wake(ms(20));
        veil.output_ready(DP1, ms(30));
        veil.advance(ms(400), &outputs(&[DP1]));
        assert!(matches!(veil.phase(), VeilPhase::Clear));
        assert_eq!(veil.alpha(ms(400)), 0.);
        assert_eq!(veil.next_deadline(&[]), None);
    }

    #[test]
    fn disabling_a_black_veil_clears_it() {
        let mut veil = clear_veil();
        veil.fade_out(ms(0));
        veil.set_config(VeilConfig {
            enabled: false,
            ..VeilConfig::default()
        });
        assert!(matches!(veil.phase(), VeilPhase::Clear));
    }

    #[test]
    fn reduced_motion_cuts() {
        let config = VeilConfig::default().with_reduced_motion(true);
        assert_eq!(config.out, Duration::ZERO);
        assert_eq!(config.into, Duration::ZERO);

        let mut veil = Veil::new(config, ms(0));
        veil.fade_in_now(ms(0));
        assert_eq!(veil.alpha(ms(0)), 0.);
        veil.advance(ms(0), &[]);
        assert!(matches!(veil.phase(), VeilPhase::Clear));

        veil.fade_out(ms(10));
        assert_eq!(veil.alpha(ms(10)), 1.);
        veil.advance(ms(10), &[]);
        assert!(matches!(veil.phase(), VeilPhase::Black { .. }));

        // The synchronized wait stays.
        let all = outputs(&[DP1]);
        veil.wake(ms(100));
        veil.advance(ms(200), &all);
        assert!(matches!(veil.phase(), VeilPhase::Waiting { .. }));
        veil.output_ready(DP1, ms(200));
        veil.advance(ms(500), &all);
        assert!(matches!(veil.phase(), VeilPhase::Clear));
    }
}
