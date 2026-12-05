#![deny(warnings)]
//! Worker 定时调度沿用领域层标准 Cron 求值器，避免双份实现。

pub use flow_domain::cron::next_cron_occurrence;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    #[test]
    fn worker_reexports_domain_cron_evaluator() {
        let base = Utc.with_ymd_and_hms(2026, 6, 1, 10, 2, 15).unwrap();
        let next = next_cron_occurrence("*/5 * * * *", base).unwrap();
        assert_eq!(next, Utc.with_ymd_and_hms(2026, 6, 1, 10, 5, 0).unwrap());
    }
}
