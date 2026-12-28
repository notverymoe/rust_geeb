//! A fixed `dt`, so a scripted run sees the same tick lengths every time.
//!
//! The rate is read once at startup, from `GEEB_FIXED_HZ` on native and
//! `?geeb_fixed_hz=` on web. Runs still come at the display's rate and the
//! tick clock still decides which of them tick; only each tick's `dt` is
//! replaced. On a display faster than the fixed rate, the game runs fast.

use crate::time::Duration;

/// Where the fixed rate is read from: an environment variable on native,
/// and a URL query parameter on web.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
const SOURCE: &str = "GEEB_FIXED_HZ";
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
const SOURCE: &str = "geeb_fixed_hz";

/// Returns the fixed `dt` requested at startup, or `None` if none was, or
/// with a warning if the value isn't a positive, finite rate in hertz.
pub(crate) fn requested_fixed_dt() -> Option<Duration> {
    let raw = crate::logger::requested(SOURCE)?;
    let dt = parse_fixed_hz(&raw);
    match dt {
        Some(dt) => log::info!("Every tick's dt is fixed at {dt:?} ({SOURCE}={raw})"),
        None => log::warn!("Ignoring {SOURCE}={raw}: not a positive rate in hertz"),
    }
    dt
}

/// Returns the `dt` a run's tick gets, `fixed` in place of the `measured`
/// one if a fixed rate was requested, and adds it to `game_time`. A run that
/// doesn't tick (`measured` is `None`) gets `None` and adds nothing.
pub(crate) fn game_dt(
    measured: Option<Duration>,
    fixed: Option<Duration>,
    game_time: &mut Duration,
) -> Option<Duration> {
    let dt = measured.map(|dt| fixed.unwrap_or(dt));
    if let Some(dt) = dt {
        // A very slow rate's ticks add up quickly.
        *game_time = game_time.saturating_add(dt);
    }
    dt
}

/// Returns the `dt` of a rate of `raw` hertz, or `None` if `raw` isn't a
/// positive, finite number, or its period is too long or short for a
/// `Duration`.
fn parse_fixed_hz(raw: &str) -> Option<Duration> {
    let hz: f64 = raw.trim().parse().ok()?;
    if !hz.is_finite() || hz <= 0.0 {
        return None;
    }
    Duration::try_from_secs_f64(hz.recip()).ok().filter(|dt| !dt.is_zero())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_becomes_its_period() {
        assert_eq!(parse_fixed_hz("50"), Some(Duration::from_millis(20)));
        assert_eq!(parse_fixed_hz(" 0.5 "), Some(Duration::from_secs(2)), "trimmed, and fractional");
    }

    #[test]
    fn anything_but_a_usable_positive_rate_is_rejected() {
        for raw in ["0", "-60", "inf", "NaN", "sixty", "", "1e-30", "1e-320", "1e30"] {
            assert_eq!(parse_fixed_hz(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn a_fixed_dt_replaces_the_measured_one() {
        let mut game_time = Duration::ZERO;
        let fixed = Some(Duration::from_millis(20));
        assert_eq!(game_dt(Some(Duration::from_millis(7)), fixed, &mut game_time), fixed);
        assert_eq!(game_dt(Some(Duration::from_millis(33)), fixed, &mut game_time), fixed);
    }

    #[test]
    fn without_a_fixed_dt_the_measured_one_passes_through() {
        let mut game_time = Duration::ZERO;
        let measured = Some(Duration::from_millis(7));
        assert_eq!(game_dt(measured, None, &mut game_time), measured);
        assert_eq!(game_time, Duration::from_millis(7));
    }

    #[test]
    fn game_time_sums_the_replaced_dts_and_skips_runs_that_dont_tick() {
        let mut game_time = Duration::ZERO;
        let fixed = Some(Duration::from_millis(20));
        game_dt(Some(Duration::from_millis(7)), fixed, &mut game_time);
        assert_eq!(game_dt(None, fixed, &mut game_time), None);
        game_dt(Some(Duration::from_millis(33)), fixed, &mut game_time);
        assert_eq!(game_time, Duration::from_millis(40));
    }
}
