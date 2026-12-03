//! How long a driver waits before it starts another session.

use zae_tunnel_core::{Backoff, UnixMillis};

const START: u64 = 1_764_633_600_000;

fn time(millis: u64) -> UnixMillis {
    UnixMillis::new(millis).unwrap()
}

/// How long it is until the next session may be started.
fn wait(backoff: &mut Backoff, now: u64) -> u64 {
    let next = backoff.next(time(now));
    next.map_or(0, |next| next.get() - now)
}

/// A session that opens and lasts so long, and the time at its end.
fn session(backoff: &mut Backoff, now: &mut u64, lasts: u64) {
    backoff.opened(time(*now));
    *now += lasts;
    backoff.ended(time(*now));
}

#[test]
fn the_first_session_waits_for_nothing() {
    assert_eq!(Backoff::default().next(time(START)), None);
}

#[test]
fn each_session_that_fails_doubles_the_wait_up_to_a_minute() {
    let (mut backoff, mut now) = (Backoff::default(), START);
    for seconds in [1, 2, 4, 8, 16, 32, 60, 60, 60] {
        backoff.ended(time(now));
        assert_eq!(wait(&mut backoff, now), seconds * 1000);
        now += seconds * 1000 - 1;
        assert_eq!(wait(&mut backoff, now), 1);
        now += 1;
        assert_eq!(wait(&mut backoff, now), 0);
    }
}

#[test]
fn a_session_that_lasts_less_than_a_minute_doubles_the_wait_too() {
    let (mut backoff, mut now) = (Backoff::default(), START);
    for (lasts, seconds) in [(0, 1), (59_999, 2), (10_000, 4)] {
        session(&mut backoff, &mut now, lasts);
        assert_eq!(wait(&mut backoff, now), seconds * 1000);
        now += seconds * 1000;
    }

    session(&mut backoff, &mut now, 60_000);
    assert_eq!(wait(&mut backoff, now), 0);
    session(&mut backoff, &mut now, 0);
    assert_eq!(wait(&mut backoff, now), 1000);
}

/// What was asked for so long that it failed later than a minute is not a session
/// that lasted.
#[test]
fn a_session_that_did_not_open_failed_however_long_it_took() {
    let (mut backoff, mut now) = (Backoff::default(), START);
    session(&mut backoff, &mut now, 0);
    now += 600_000;
    backoff.ended(time(now));
    assert_eq!(wait(&mut backoff, now), 2000);
}

#[test]
fn a_clock_that_steps_back_does_not_end_a_wait_or_lengthen_it() {
    let (mut backoff, now) = (Backoff::default(), START);
    backoff.ended(time(now));
    let back = now - 3_600_000;
    assert_eq!(wait(&mut backoff, back), 1000);
    assert_eq!(wait(&mut backoff, back + 400), 600);
    // A machine that slept waits no longer.
    assert_eq!(wait(&mut backoff, now), 0);
}
