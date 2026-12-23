use std::time::{SystemTime, UNIX_EPOCH};

/// Windows FILETIME value of the Unix epoch (100 ns ticks since 1601-01-01).
pub const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;

/// Convert a wall time to a Windows FILETIME tick count.
pub fn system_time_to_filetime(time: SystemTime) -> u64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            let ticks = duration.as_nanos() / 100;
            let ticks = u64::try_from(ticks).unwrap_or(u64::MAX);
            ticks.saturating_add(FILETIME_UNIX_EPOCH)
        }
        Err(_) => FILETIME_UNIX_EPOCH,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_epoch_matches_constant() {
        assert_eq!(system_time_to_filetime(UNIX_EPOCH), FILETIME_UNIX_EPOCH);
    }
}
