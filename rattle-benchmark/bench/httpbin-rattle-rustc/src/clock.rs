//! HTTP dates, and pauses.

use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Seconds since 1970.
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |time| time.as_secs_f64())
}

/// A date as in `Tue, 22 Dec 2026 20:15:35 GMT`, by Howard Hinnant's algorithm for civil dates.
pub fn http_date(seconds: u64) -> String {
    let days = seconds / 86400;
    let second = seconds % 86400;
    let shifted = days + 719468;
    let era = shifted / 146097;
    let day_of_era = shifted % 146097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = (shifted_month + 2) % 12;
    let year = year_of_era + era * 400 + (month < 2) as u64;
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        DAYS[(days % 7) as usize],
        day,
        MONTHS[month as usize],
        year,
        second / 3600,
        second / 60 % 60,
        second % 60
    )
}

/// The seconds of a date in the form that `http_date` writes, the one that clients send back.
pub fn parse_http_date(text: &str) -> Option<u64> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let [_, day, month, year, time, "GMT"] = words.as_slice() else { return None };
    let day: u64 = day.parse().ok()?;
    let month = MONTHS.iter().position(|name| name == month)? as u64;
    let year: u64 = year.parse().ok()?;
    let fields: Vec<u64> = time.split(':').filter_map(|field| field.parse().ok()).collect();
    let [hour, minute, second] = fields.as_slice() else { return None };
    if !(1970..=9999).contains(&year) || day == 0 || day > 31 || *hour > 23 || *minute > 59 || *second > 60 {
        return None;
    }
    let shifted_year = if month < 2 { year - 1 } else { year };
    let shifted_month = (month + 10) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let days = shifted_year * 365 + shifted_year / 4 - shifted_year / 100 + shifted_year / 400 + day_of_year;
    Some(days.checked_sub(719468)? * 86400 + hour * 3600 + minute * 60 + second)
}

/// Sleeps, unless `seconds` isn't above zero.
pub fn pause(seconds: f64) {
    if seconds > 0.0 {
        thread::sleep(Duration::from_secs_f64(seconds.min(1e9)));
    }
}
