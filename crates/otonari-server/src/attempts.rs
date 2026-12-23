//! Slows down whoever guesses the password.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

const MOST: usize = 5;
const WINDOW: Duration = Duration::from_secs(5 * 60);

/// Wrong passwords of the last minutes, by address.
#[derive(Debug, Default)]
pub struct Attempts(Mutex<HashMap<IpAddr, Vec<Instant>>>);

impl Attempts {
    /// Counts as wrong until `forgive`, so that many guesses at once do not slip through. Fails with
    /// how long to wait.
    pub fn begin(&self, address: IpAddr, now: Instant) -> Result<(), Duration> {
        let mut attempts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        attempts.retain(|_, times| {
            times.retain(|time| now.duration_since(*time) < WINDOW);
            !times.is_empty()
        });
        let times = attempts.entry(network(address)).or_default();
        match times.first() {
            Some(first) if times.len() >= MOST => {
                Err(WINDOW.saturating_sub(now.duration_since(*first)))
            }
            _ => {
                times.push(now);
                Ok(())
            }
        }
    }

    pub fn forgive(&self, address: IpAddr) {
        let mut attempts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        attempts.remove(&network(address));
    }
}

/// Everybody with IPv6 has at least 2^64 addresses that start the same.
fn network(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => {
            let [a, b, c, d, ..] = address.segments();
            [a, b, c, d, 0, 0, 0, 0].into()
        }
        address @ IpAddr::V4(_) => address,
    }
}

/// Each check of a password takes a lot of memory.
const CHECKS_AT_ONCE: usize = 2;

/// Checks of passwords, a few at a time.
#[derive(Debug)]
pub struct Checks(Arc<Semaphore>);

impl Default for Checks {
    fn default() -> Self {
        Self(Arc::new(Semaphore::new(CHECKS_AT_ONCE)))
    }
}

impl Checks {
    pub async fn run(&self, check: impl FnOnce() -> bool + Send + 'static) -> bool {
        let Ok(turn) = self.0.clone().acquire_owned().await else {
            return false;
        };
        let check = tokio::task::spawn_blocking(move || {
            // The check goes on when its client hangs up, and so does its turn.
            let _turn = turn;
            check()
        });
        check.await.unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guessing_has_an_end() {
        let attempts = Attempts::default();
        let [one, other]: [IpAddr; 2] = ["192.0.2.1", "192.0.2.2"].map(|ip| ip.parse().unwrap());
        let start = Instant::now();
        for _ in 0..MOST {
            attempts.begin(one, start).unwrap();
        }
        let wait = attempts.begin(one, start + Duration::from_secs(60));
        assert_eq!(wait, Err(Duration::from_secs(4 * 60)));
        attempts.begin(other, start).unwrap();
        attempts.begin(one, start + WINDOW).unwrap();
        assert_eq!(
            attempts.0.lock().unwrap().len(),
            1,
            "old ones are forgotten"
        );
    }

    #[test]
    fn the_right_password_clears_the_count() {
        let attempts = Attempts::default();
        let address = "192.0.2.1".parse().unwrap();
        for _ in 0..3 * MOST {
            attempts.begin(address, Instant::now()).unwrap();
            attempts.forgive(address);
        }
    }

    #[test]
    fn neighbours_in_ipv6_count_together() {
        let same = ["2001:db8::1", "2001:db8::ffff:1"].map(|ip| network(ip.parse().unwrap()));
        assert_eq!(same[0], same[1]);
        assert_ne!(same[0], network("2001:db8:0:1::1".parse().unwrap()));
        let mapped = network("::ffff:192.0.2.1".parse().unwrap());
        assert_eq!(mapped, "192.0.2.1".parse::<IpAddr>().unwrap());
    }

    #[tokio::test]
    async fn hanging_up_does_not_make_room_for_more_checks() {
        let checks = Checks::default();
        let (finish, finished) = std::sync::mpsc::channel::<()>();
        let finished = Arc::new(Mutex::new(finished));
        for _ in 0..CHECKS_AT_ONCE {
            let finished = finished.clone();
            let slow = checks.run(move || finished.lock().unwrap().recv().is_ok());
            let hung_up = tokio::time::timeout(Duration::from_millis(20), slow).await;
            assert!(hung_up.is_err());
        }
        assert_eq!(checks.0.available_permits(), 0);
        drop(finish);
        let next = tokio::time::timeout(Duration::from_secs(5), checks.run(|| true)).await;
        assert_eq!(next, Ok(true));
    }
}
