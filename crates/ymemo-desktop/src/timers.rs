//! The app's own clocks: idle lock, snapping, remembering where windows are, the times in the
//! list, the daily update check and a sync daemon that has died.

use slint::{ComponentHandle, TimerMode};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use crate::list::refresh_list;
use crate::lock::lock_now;
use crate::state::{Ctx, Ui};
use crate::sticky::{self, snap_tick, GEOMETRY_INTERVAL, SNAP_INTERVAL};

/// How often idleness is checked; fine-grained enough against a setting in minutes.
const IDLE_CHECK_INTERVAL: Duration = Duration::from_secs(20);

/// Everything here stops when its timer is dropped, so the caller keeps this for as long as
/// the event loop runs.
pub(crate) struct Timers {
    _idle: slint::Timer,
    _snap: slint::Timer,
    _geometry: slint::Timer,
    _times: slint::Timer,
    _updates: slint::Timer,
    _daemon: slint::Timer,
}

/// Starts every timer; see [`Timers`].
pub(crate) fn start(ctx: &Ctx, ui: &Ui, unlocked: &Rc<Cell<bool>>) -> Timers {
    Timers {
        _idle: idle_lock(ctx, ui, unlocked),
        _snap: snapping(ctx),
        _geometry: geometry(ctx, ui),
        _times: row_times(ctx, ui),
        _updates: updates(ctx),
        _daemon: daemon(ctx),
    }
}

/// How long the machine slept between two ticks, from the two clocks' accounts of it. Linux
/// stops `Instant` during a suspend, so a laptop left shut all night had been idle for
/// minutes. Seconds of difference are the wall clock being corrected, not sleep.
fn asleep(monotonic: Duration, wall: Duration) -> Duration {
    let gap = wall.saturating_sub(monotonic);
    if gap < IDLE_CHECK_INTERVAL { Duration::ZERO } else { gap }
}

/// Idle auto-lock.
fn idle_lock(ctx: &Ctx, ui: &Ui, unlocked: &Rc<Cell<bool>>) -> slint::Timer {
    let timer = slint::Timer::default();
    let ctx = ctx.clone();
    let lock_weak = ui.lock.as_weak();
    let list_weak = ui.list.as_weak();
    let unlocked = unlocked.clone();
    let last_tick = Cell::new((Instant::now(), SystemTime::now()));
    timer.start(TimerMode::Repeated, IDLE_CHECK_INTERVAL, move || {
        let (tick, wall) = last_tick.replace((Instant::now(), SystemTime::now()));
        let slept = asleep(tick.elapsed(), wall.elapsed().unwrap_or_default());
        if let Some(earlier) = ctx.last_activity.get().checked_sub(slept) {
            ctx.last_activity.set(earlier);
        }
        let minutes = ctx.settings.borrow().idle_lock_minutes;
        if minutes <= 0 || !unlocked.get() {
            return;
        }
        if ctx.last_activity.get().elapsed() < Duration::from_secs(minutes as u64 * 60) {
            return;
        }
        let (Some(lock), Some(list)) = (lock_weak.upgrade(), list_weak.upgrade()) else {
            return;
        };
        lock_now(&ctx, &lock, &list, &unlocked);
    });
    timer
}

/// Magnetic snapping: a sticky that stops moving clips to the screen or another sticky's
/// edge. Works where window positions are readable (X11), inert on Wayland.
fn snapping(ctx: &Ctx) -> slint::Timer {
    let timer = slint::Timer::default();
    let stickies = ctx.stickies.clone();
    timer.start(TimerMode::Repeated, SNAP_INTERVAL, move || snap_tick(&stickies));
    timer
}

/// Remembering where the windows are, so a desk stays arranged across a restart — and
/// bringing back any a change of monitors left off every screen.
///
/// Polled, because Slint has no "the window moved" callback — the same reason the snapping
/// is a poll. Far slower than that one: this one writes a file.
fn geometry(ctx: &Ctx, ui: &Ui) -> slint::Timer {
    let timer = slint::Timer::default();
    let ctx = ctx.clone();
    let list_weak = ui.list.as_weak();
    let (lock, settings, security, history, approve) = (
        ui.lock.as_weak(),
        ui.settings.as_weak(),
        ui.security.as_weak(),
        ui.history.as_weak(),
        ui.approve.as_weak(),
    );
    timer.start(TimerMode::Repeated, GEOMETRY_INTERVAL, move || {
        if let Some(list) = list_weak.upgrade() {
            let (lock, settings, security, history, approve) = (
                lock.upgrade(),
                settings.upgrade(),
                security.upgrade(),
                history.upgrade(),
                approve.upgrade(),
            );
            let others: Vec<&dyn sticky::AppWindow> = [
                lock.as_ref().map(|w| w as &dyn sticky::AppWindow),
                settings.as_ref().map(|w| w as &dyn sticky::AppWindow),
                security.as_ref().map(|w| w as &dyn sticky::AppWindow),
                history.as_ref().map(|w| w as &dyn sticky::AppWindow),
                approve.as_ref().map(|w| w as &dyn sticky::AppWindow),
            ]
            .into_iter()
            .flatten()
            .collect();
            sticky::rescue_offscreen(&ctx, &list, &others);
            sticky::remember_geometry(&ctx, &list);
        }
    });
    timer
}

/// Keeps "just now" and "3 hours ago" in the list true. The list was only rewritten when
/// something changed, so on a quiet desk a memo stayed "just now" for as long as it was open.
fn row_times(ctx: &Ctx, ui: &Ui) -> slint::Timer {
    let timer = slint::Timer::default();
    let ctx = ctx.clone();
    let list_weak = ui.list.as_weak();
    let day = Cell::new(chrono::Local::now().date_naive());
    timer.start(TimerMode::Repeated, Duration::from_secs(60), move || {
        let today = chrono::Local::now().date_naive();
        if day.replace(today) != today {
            sticky::refresh_dates(&ctx);
        }
        if list_weak.upgrade().is_some_and(|l| l.window().is_visible()) {
            if let Some(v) = ctx.vault_ref() {
                refresh_list(&v, &ctx.model, &ctx.collapsed.borrow(), &ctx.query.borrow());
            }
        }
    });
    timer
}

/// Asks for updates while the app stays up. It lives in the tray for weeks, and only a restart
/// used to ask.
fn updates(ctx: &Ctx) -> slint::Timer {
    let timer = slint::Timer::default();
    let ctx = ctx.clone();
    timer.start(TimerMode::Repeated, Duration::from_secs(60 * 60), move || {
        crate::update::check_if_due(&ctx);
    });
    timer
}

/// Notices a sync daemon that has died and starts it again.
fn daemon(ctx: &Ctx) -> slint::Timer {
    let timer = slint::Timer::default();
    let ctx = ctx.clone();
    timer.start(TimerMode::Repeated, Duration::from_secs(30), move || {
        crate::sync::keep_running(&ctx);
    });
    timer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suspend_counts_as_idle_time_and_a_clock_correction_does_not() {
        let secs = Duration::from_secs;
        assert_eq!(asleep(secs(20), secs(20)), Duration::ZERO);
        assert_eq!(asleep(secs(20), secs(22)), Duration::ZERO);
        assert_eq!(asleep(secs(20), secs(0)), Duration::ZERO);
        assert_eq!(asleep(secs(20), secs(20 + 3600)), secs(3600));
    }
}
