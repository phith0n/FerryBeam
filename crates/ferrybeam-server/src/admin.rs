//! The operator's commands: plans and activation codes.
//!
//! They work on the configured database file directly, also while the server
//! runs: SQLite serialises the writers. All dates are UTC.

use std::{fmt::Write as _, path::Path};

use clap::Subcommand;
use ferrybeam_api::{auth::unix_time_ms, types::DeviceId};
use ferrybeam_server::{
    db::Db,
    plan::{format_code, generate_code, CodeRow, NewCodes, PlanRow},
};
use serde_json::json;

const DAY_MS: u64 = 86_400_000;

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Show, give and end plans.
    #[command(subcommand)]
    Plan(PlanCommand),
    /// Create and show activation codes.
    #[command(subcommand)]
    Code(CodeCommand),
}

#[derive(Subcommand, Debug)]
pub enum PlanCommand {
    /// List every plan with the devices it covers.
    List {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Give a device's group days of plan, on top of what it has.
    Grant {
        /// Device ID, 64 lowercase hex characters.
        device: DeviceId,
        /// Days to add.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=36_500))]
        days: u32,
        /// Free text shown by `plan list`; used only when this starts a plan.
        #[arg(long)]
        note: Option<String>,
    },
    /// End the plan that covers a device, for every device it covers.
    Revoke {
        /// Device ID, 64 lowercase hex characters.
        device: DeviceId,
    },
}

#[derive(Subcommand, Debug)]
pub enum CodeCommand {
    /// Create activation codes and print them, one per line.
    New {
        /// Days of plan a code adds.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=36_500))]
        days: u32,
        /// How many codes to create.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=10_000))]
        count: u32,
        /// How many different plans can use each code.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        uses: u32,
        /// Last day (UTC) a code can be redeemed.
        #[arg(long, value_name = "YYYY-MM-DD", value_parser = parse_date)]
        redeem_by: Option<u64>,
        /// Free text shown by `code list`.
        #[arg(long)]
        note: Option<String>,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// List every code.
    List {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
}

/// Runs one command on the database at `path` and returns what to print.
pub async fn run(command: Command, path: &Path) -> Result<String, String> {
    // Opening would create a missing file, and codes made in a mistyped
    // place would never work.
    if !path.is_file() {
        return Err(format!(
            "no database at {} (the server creates it on its first start)",
            path.display()
        ));
    }
    let now_ms = unix_time_ms();
    let text = |e: ferrybeam_server::db::DbError| e.to_string();
    let db = Db::open(path).map_err(text)?;
    match command {
        Command::Plan(PlanCommand::List { json }) => {
            let plans = db.list_plans().await.map_err(text)?;
            Ok(if json {
                pretty(plans.iter().map(|p| plan_json(p, now_ms)).collect())
            } else {
                plans.iter().map(|p| plan_text(p, now_ms)).collect()
            })
        }
        Command::Plan(PlanCommand::Grant { device, days, note }) => {
            db.grant_plan(device, days, note, now_ms)
                .await
                .map_err(text)?;
            let plans = db.list_plans().await.map_err(text)?;
            Ok(plans
                .iter()
                .filter(|p| p.members.iter().any(|m| m.device == device))
                .map(|p| plan_text(p, now_ms))
                .collect())
        }
        Command::Plan(PlanCommand::Revoke { device }) => {
            if db.revoke_plan(device).await.map_err(text)? {
                Ok("plan revoked\n".into())
            } else {
                Err("no plan covers this device".into())
            }
        }
        Command::Code(CodeCommand::New {
            days,
            count,
            uses,
            redeem_by,
            note,
            json,
        }) => {
            // The whole last day counts.
            let redeem_by_ms = redeem_by.map(|day| day + DAY_MS);
            if redeem_by_ms.is_some_and(|end| end <= now_ms) {
                return Err("--redeem-by is in the past".into());
            }
            let codes = (0..count)
                .map(|_| generate_code())
                .collect::<Result<Vec<_>, _>>()
                .map_err(text)?;
            let batch = NewCodes {
                codes: codes.clone(),
                days,
                max_uses: uses,
                redeem_by_ms,
                note: note.clone(),
            };
            db.create_codes(batch, now_ms).await.map_err(text)?;
            Ok(if json {
                let row = |code| CodeRow {
                    code,
                    days,
                    max_uses: uses,
                    uses: 0,
                    redeem_by_ms,
                    note: note.clone(),
                    created_at_ms: now_ms,
                };
                pretty(codes.into_iter().map(|c| code_json(&row(c))).collect())
            } else {
                codes.iter().map(|c| format_code(c) + "\n").collect()
            })
        }
        Command::Code(CodeCommand::List { json }) => {
            let codes = db.list_codes().await.map_err(text)?;
            Ok(if json {
                pretty(codes.iter().map(code_json).collect())
            } else {
                codes.iter().map(code_text).collect()
            })
        }
    }
}

fn pretty(rows: Vec<serde_json::Value>) -> String {
    format!("{:#}\n", serde_json::Value::Array(rows))
}

fn plan_json(plan: &PlanRow, now_ms: u64) -> serde_json::Value {
    let devices: Vec<_> = plan
        .members
        .iter()
        .map(|m| {
            json!({
                "device": m.device,
                "platform": m.platform,
                "last_seen_ms": m.last_seen_ms,
                "joined_at_ms": m.joined_at_ms,
            })
        })
        .collect();
    json!({
        "id": hex::encode(plan.id),
        "expires_at_ms": plan.expires_at_ms,
        "ended": plan.expires_at_ms <= now_ms,
        "source": plan.source,
        "note": plan.note,
        "created_at_ms": plan.created_at_ms,
        "devices": devices,
    })
}

fn plan_text(plan: &PlanRow, now_ms: u64) -> String {
    let verb = if plan.expires_at_ms <= now_ms {
        "ended"
    } else {
        "ends"
    };
    let mut out = format!("{verb} {}  {}", date_time(plan.expires_at_ms), plan.source);
    if let Some(note) = &plan.note {
        let _ = write!(out, "  {note}");
    }
    out.push('\n');
    if plan.members.is_empty() {
        out.push_str("  no devices\n");
    }
    for m in &plan.members {
        let _ = match (&m.platform, m.last_seen_ms) {
            (Some(platform), Some(seen)) => writeln!(
                out,
                "  {}  {platform}  last seen {}",
                m.device,
                date_time(seen)
            ),
            _ => writeln!(out, "  {}  not registered", m.device),
        };
    }
    out
}

fn code_json(row: &CodeRow) -> serde_json::Value {
    json!({
        "code": format_code(&row.code),
        "days": row.days,
        "uses": row.uses,
        "max_uses": row.max_uses,
        "redeem_by": row.redeem_by_ms.map(last_day),
        "note": row.note,
        "created_at_ms": row.created_at_ms,
    })
}

fn code_text(row: &CodeRow) -> String {
    let mut out = format!(
        "{}  {} days  used {}/{}  created {}",
        format_code(&row.code),
        row.days,
        row.uses,
        row.max_uses,
        date(row.created_at_ms),
    );
    if let Some(end) = row.redeem_by_ms {
        let _ = write!(out, "  redeem by {}", last_day(end));
    }
    if let Some(note) = &row.note {
        let _ = write!(out, "  {note}");
    }
    out.push('\n');
    out
}

/// The last day before a deadline, which is the start of the day after it.
fn last_day(end_ms: u64) -> String {
    date(end_ms.saturating_sub(1))
}

fn date_time(ms: u64) -> String {
    let secs = ms / 1000 % 86_400;
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        date(ms),
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

fn is_leap(year: u64) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

fn month_days(year: u64) -> [u64; 12] {
    let february = if is_leap(year) { 29 } else { 28 };
    [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

/// Days from 1970-01-01 to the first day of `year` (1970 or later).
fn days_before_year(year: u64) -> u64 {
    let leaps = |y: u64| y / 4 - y / 100 + y / 400;
    (year - 1970) * 365 + leaps(year - 1) - leaps(1969)
}

/// `YYYY-MM-DD` of a Unix time in milliseconds.
fn date(ms: u64) -> String {
    let days = ms / DAY_MS;
    // Never too late; at most a few years too early for the dates in use.
    let mut year = 1970 + days / 366;
    while days_before_year(year + 1) <= days {
        year += 1;
    }
    let mut day = days - days_before_year(year);
    let mut month = 0;
    for length in month_days(year) {
        if day < length {
            break;
        }
        day -= length;
        month += 1;
    }
    format!("{year:04}-{:02}-{:02}", month + 1, day + 1)
}

/// The start of a `YYYY-MM-DD` day, Unix milliseconds.
fn parse_date(text: &str) -> Result<u64, String> {
    let parse = || {
        let digits = |s: &str, n: usize| {
            (s.len() == n && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<u64>().ok())
                .flatten()
        };
        let mut parts = text.split('-');
        let year = digits(parts.next()?, 4).filter(|y| *y >= 1970)?;
        let month = digits(parts.next()?, 2).filter(|m| (1..=12).contains(m))? as usize;
        let months = month_days(year);
        let day = digits(parts.next()?, 2).filter(|d| (1..=months[month - 1]).contains(d))?;
        if parts.next().is_some() {
            return None;
        }
        let before: u64 = months[..month - 1].iter().sum();
        Some((days_before_year(year) + before + day - 1) * DAY_MS)
    };
    parse().ok_or_else(|| "expected a date like 2027-12-31".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip_and_impossible_ones_are_refused() {
        for (text, ms) in [
            ("1970-01-01", 0),
            ("2000-02-29", 951_782_400_000),
            ("2026-01-01", 1_767_225_600_000),
            ("2028-12-31", 1_861_833_600_000),
        ] {
            assert_eq!(parse_date(text), Ok(ms), "{text}");
            assert_eq!(date(ms), text);
            assert_eq!(date(ms + DAY_MS - 1), text);
        }
        // Every day of 400 years, across all leap year rules.
        for day in 0..146_097 {
            assert_eq!(parse_date(&date(day * DAY_MS)), Ok(day * DAY_MS));
        }
        for bad in [
            "",
            "2027-02-29",
            "2100-02-29",
            "2027-13-01",
            "2027-00-01",
            "2027-04-31",
            "2027-01-00",
            "2027-1-1",
            "+027-01-01",
            "2027-01-01-01",
            "1969-12-31",
            "tomorrow",
        ] {
            assert!(parse_date(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn times_are_shown_in_utc() {
        assert_eq!(date_time(1_767_225_600_000), "2026-01-01 00:00:00 UTC");
        assert_eq!(date_time(1_767_225_599_999), "2025-12-31 23:59:59 UTC");
    }
}
