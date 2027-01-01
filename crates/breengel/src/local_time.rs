//! Local time as a desktop shows it: clocks, and the dates of files.
//!
//! The zone and the choice between 12 hours and 24 are the system's (`breengel_system::local_time`).

use std::time::{SystemTime, UNIX_EPOCH};

use breengel_system::local_time as system;
pub use system::{hours_24, offset, read_hours_24};

/// The zone's short name at `secs`: both halves of the year of US Eastern time are ET.
fn label(secs: i64) -> String {
    let label = system::label(secs);
    if matches!(label.as_str(), "EST" | "EDT") { "ET".into() } else { label }
}

fn time_of_day(secs: i64, seconds: bool) -> String {
    let second = (secs + offset(secs)).rem_euclid(86_400);
    format!("{} {}", libbui::clock::time_of_day(second, seconds, hours_24()), label(secs))
}

/// `secs` after the epoch as a clock shows it: `3:42:07 PM ET`, or `15:42:07 ET` with 24 hours.
pub fn clock(secs: i64) -> String {
    time_of_day(secs, true)
}

/// The same to the minute: `3:42 PM ET`.
pub fn minute(secs: i64) -> String {
    time_of_day(secs, false)
}

/// `secs` after the epoch for a file's name, with nothing in it that a file system or a share refuses
/// there: `Dec 25, 7.32.10 PM`, or `Dec 25, 19.32.10` with 24 hours.
pub fn in_file_name(secs: i64) -> String {
    file_name(secs + offset(secs), hours_24())
}

fn file_name(local: i64, hours_24: bool) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (month, day) = month_and_day(local.div_euclid(86_400));
    let time = libbui::clock::time_of_day(local.rem_euclid(86_400), true, hours_24).replace(':', ".");
    format!("{} {day}, {time}", MONTHS[month])
}

/// The month, from 0, and the day of the month, from 1, of a day counted from January 1, 1970, in the
/// Gregorian calendar.
fn month_and_day(day: i64) -> (usize, i64) {
    const ERA: i64 = 146_097; // 400 years
    // Years that begin in March end with the leap day, and their first 153 days are five months.
    let in_era = (day + 719_468).rem_euclid(ERA);
    let year = (in_era - in_era / 1_460 + in_era / 36_524 - in_era / (ERA - 1)) / 365;
    let in_year = in_era - (365 * year + year / 4 - year / 100);
    let month = (5 * in_year + 2) / 153;
    (((month + 2) % 12) as usize, in_year - (153 * month + 2) / 5 + 1)
}

/// Another number once the zone is another, or the choice of 24 hours is: a window that shows dates
/// draws them again then.
pub fn zone() -> u64 {
    system::changes()
}

/// The time now, in seconds after the epoch.
pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_s_name_has_the_day_and_the_time_without_colons() {
        for (secs, twelve, day) in [
            (1_768_478_400, "Jan 15, 12.00.00 PM", "Jan 15, 12.00.00"),
            (951_782_400, "Feb 29, 12.00.00 AM", "Feb 29, 00.00.00"),
            (951_868_799, "Feb 29, 11.59.59 PM", "Feb 29, 23.59.59"),
            (4_107_542_400, "Mar 1, 12.00.00 AM", "Mar 1, 00.00.00"),
            (1_798_761_599, "Dec 31, 11.59.59 PM", "Dec 31, 23.59.59"),
            (-1, "Dec 31, 11.59.59 PM", "Dec 31, 23.59.59"),
        ] {
            assert_eq!((file_name(secs, false), file_name(secs, true)), (twelve.into(), day.into()), "{secs}");
        }
    }
}
