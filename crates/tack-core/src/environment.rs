//! The environment block: facts about the machine, added to every system
//! prompt.
//!
//! This module exists because a model that does not know the operating system
//! or the shell writes commands for the wrong one.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::workspace::Workspace;

/// The environment block for `workspace`, where `shell` is the program the
/// shell tool runs.
pub fn environment_block(workspace: &Workspace, shell: &str) -> String {
    let root = workspace.root();
    let in_git = root.ancestors().any(|dir| dir.join(".git").exists());
    format!(
        "# Environment\n\
         - Operating system: {}\n\
         - Shell used by the shell tool: {shell}\n\
         - Workspace folder: {}\n\
         - Today's date: {} (UTC)\n\
         - Workspace is in a git repository: {}",
        std::env::consts::OS,
        root.display(),
        today_utc(),
        if in_git { "yes" } else { "no" },
    )
}

/// Today's date in UTC as `YYYY-MM-DD`.
pub fn today_utc() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let (year, month, day) = civil_from_days(seconds / 86_400);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Converts days since 1970-01-01 to a calendar date (year, month, day).
///
/// This is Howard Hinnant's `civil_from_days` algorithm, restricted to dates
/// on or after 1970. It counts in 400-year eras from 0000-03-01, so leap days
/// fall at the end of each counted year.
// ponytail: UTC only. A local date needs time zone data, which means a date
// crate (`jiff` or `time`). Add one if "today" being off by a few hours near
// midnight ever matters.
fn civil_from_days(days_since_epoch: u64) -> (u64, u64, u64) {
    let days = days_since_epoch + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_days_to_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(59), (1970, 3, 1));
        // Leap day 2000 (a century year that is a leap year), and its neighbours.
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(11_017), (2000, 3, 1));
        // 2026-12-03 and the year's end.
        assert_eq!(civil_from_days(20_790), (2026, 12, 3));
        assert_eq!(civil_from_days(20_818), (2026, 12, 31));
        assert_eq!(civil_from_days(20_819), (2027, 1, 1));
    }

    #[test]
    fn block_names_the_shell_and_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::new(dir.path()).unwrap();
        let block = environment_block(&workspace, "bash");
        assert!(block.contains("- Shell used by the shell tool: bash"));
        assert!(block.contains(&workspace.root().display().to_string()));
        assert!(block.contains("git repository: no"));
    }
}
