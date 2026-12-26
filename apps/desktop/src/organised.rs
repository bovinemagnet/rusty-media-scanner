//! The detail panel's words for what an item belongs to and what was recorded of it. See record
//! 0007.

use jiff::{Timestamp, tz::TimeZone};
use scanner_storage::{InSeries, Loan, Organised};

use crate::collection_table::added_label;

/// A heading and its labelled lines.
pub type Section = (&'static str, Vec<(&'static str, String)>);

/// What there is to show, without the empty lines and sections. `now` decides what is overdue.
pub fn sections(item: &Organised, now: i64, zone: &TimeZone) -> Vec<Section> {
    let date = |millis| added_label(millis, zone);
    let joined = |names: &[String], by| Some(names.join(by)).filter(|names| !names.is_empty());
    let (past, active): (Vec<_>, Vec<_>) = item.loans.iter().partition(|l| l.returned_at.is_some());
    let lines = |loans: Vec<String>| joined(&loans, "\n");
    let sections = [
        (
            "ORGANISED",
            vec![
                ("Tags", joined(&item.tags, ", ")),
                ("Shelves", joined(&item.shelves, ", ")),
                (
                    "Location",
                    item.location.as_ref().map(|path| {
                        joined(path, " › ").unwrap_or("No longer in your library".into())
                    }),
                ),
                ("Series", item.series.as_ref().map(series)),
            ],
        ),
        (
            "PURCHASE",
            vec![
                ("Condition", condition(item).map(String::from)),
                (
                    "Price paid",
                    item.price_paid.map(|paid| format!("{paid:.2}")),
                ),
                ("Retailer", item.retailer.clone()),
                ("Acquired", item.acquired_at.map(date)),
                ("Value", value(item, zone)),
            ],
        ),
        ("PROGRESS", vec![("Reached", reached(item, zone))]),
        (
            "LENDING",
            vec![
                (
                    "Lent to",
                    lines(active.iter().map(|loan| lent(loan, now, zone)).collect()),
                ),
                (
                    "Before",
                    lines(past.iter().map(|loan| returned(loan, zone)).collect()),
                ),
            ],
        ),
    ];
    sections
        .into_iter()
        .map(|(heading, rows)| {
            let rows = rows.into_iter();
            let rows = rows.filter_map(|(label, value)| Some((label, value?)));
            (heading, rows.collect::<Vec<_>>())
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect()
}

fn series(series: &InSeries) -> String {
    let name = &series.name;
    match (series.position, series.total) {
        (Some(position), Some(total)) => format!("{name}, {position} of {total}"),
        (Some(position), None) => format!("{name}, number {position}"),
        (None, _) => name.clone(),
    }
}

/// MyMediaScanner's names. It reads a condition that it doesn't know as none.
fn condition(item: &Organised) -> Option<&'static str> {
    Some(match item.condition.as_deref()? {
        "mint" => "Mint",
        "nearMint" => "Near Mint",
        "good" => "Good",
        "fair" => "Fair",
        "poor" => "Poor",
        _ => return None,
    })
}

/// What it was worth when that was looked up, and how that compares with what was paid.
fn value(item: &Organised, zone: &TimeZone) -> Option<String> {
    let value = item.current_value?;
    let mut said = format!("{value:.2}");
    if let Some(checked) = item.current_value_as_of {
        said += &format!(" on {}", added_label(checked, zone));
    }
    if let Some(paid) = item.price_paid.filter(|paid| *paid != 0.0) {
        let change = value - paid;
        let sign = if change < 0.0 { '−' } else { '+' };
        let share = change / paid * 100.0;
        said += &format!(", {sign}{:.2} ({sign}{:.1}%)", change.abs(), share.abs());
    }
    Some(said)
}

fn reached(item: &Organised, zone: &TimeZone) -> Option<String> {
    if let Some(completed) = item.completed_at {
        return Some(format!("Completed on {}", added_label(completed, zone)));
    }
    item.started_at?;
    let unit = match item.progress_unit.as_deref() {
        Some("page") => Some("Page"),
        Some("chapter") => Some("Chapter"),
        Some("episode") => Some("Episode"),
        Some("minute") => Some("Minute"),
        _ => None,
    };
    Some(match (unit, item.progress_current, item.progress_total) {
        (Some(unit), Some(current), Some(total)) => format!("{unit} {current} of {total}"),
        (Some(unit), Some(current), None) => format!("{unit} {current}"),
        _ => "Started".into(),
    })
}

fn borrower(loan: &Loan) -> &str {
    loan.borrower.as_deref().unwrap_or("Someone unknown")
}

fn lent(loan: &Loan, now: i64, zone: &TimeZone) -> String {
    let mut said = format!(
        "{} since {}",
        borrower(loan),
        added_label(loan.lent_at, zone)
    );
    if let Some(due) = loan.due_at {
        said += &format!(", due {}", added_label(due, zone));
        said += &match days_overdue(due, now, zone) {
            0 => String::new(),
            1 => " (1 day overdue)".into(),
            days => format!(" ({days} days overdue)"),
        };
    }
    said
}

/// How many days ago the due day was, where the user is. MyMediaScanner stores the midnight that
/// the day starts with, and calls the loan overdue from then on; here the day itself still counts.
fn days_overdue(due: i64, now: i64, zone: &TimeZone) -> i32 {
    let day = |millis| {
        let at = Timestamp::from_millisecond(millis).ok()?;
        Some(at.to_zoned_datetime(zone.clone()).date())
    };
    match (day(due), day(now)) {
        (Some(due), Some(today)) => (today - due).get_days().max(0),
        _ => 0,
    }
}

fn returned(loan: &Loan, zone: &TimeZone) -> String {
    let date = |millis| added_label(millis, zone);
    format!(
        "{}, {} – {}",
        borrower(loan),
        date(loan.lent_at),
        loan.returned_at.map(date).unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::Offset;

    const DAY: i64 = 86_400_000;
    /// 2025-12-06 05:46:40 UTC
    const LENT: i64 = 1_765_000_000_000;

    fn said(item: &Organised, now: i64, zone: &TimeZone) -> Vec<String> {
        let mut lines = Vec::new();
        for (heading, rows) in sections(item, now, zone) {
            lines.push(heading.to_string());
            lines.extend(
                rows.iter()
                    .map(|(label, value)| format!("{label}: {value}")),
            );
        }
        lines
    }

    fn at(item: Organised) -> Vec<String> {
        said(&item, LENT, &TimeZone::UTC)
    }

    #[test]
    fn everything_is_said_under_its_heading() {
        let item = Organised {
            tags: vec!["Boxed".into(), "favourite ⭐".into()],
            shelves: vec!["Zed".into(), "Main".into()],
            location: Some(vec!["Living room".into(), "Shelf A".into()]),
            series: Some(InSeries {
                name: "Saga".into(),
                position: Some(1),
                total: Some(3),
            }),
            condition: Some("nearMint".into()),
            price_paid: Some(12.5),
            retailer: Some("A Shop".into()),
            acquired_at: Some(LENT),
            current_value: Some(15.0),
            current_value_as_of: Some(LENT + DAY),
            progress_current: Some(120),
            progress_total: Some(300),
            progress_unit: Some("page".into()),
            started_at: Some(LENT),
            completed_at: None,
            loans: vec![Loan {
                borrower: Some("Zoë".into()),
                lent_at: LENT,
                due_at: None,
                returned_at: None,
            }],
        };
        assert_eq!(
            at(item),
            [
                "ORGANISED",
                "Tags: Boxed, favourite ⭐",
                "Shelves: Zed, Main",
                "Location: Living room › Shelf A",
                "Series: Saga, 1 of 3",
                "PURCHASE",
                "Condition: Near Mint",
                "Price paid: 12.50",
                "Retailer: A Shop",
                "Acquired: Dec 6, 2025",
                "Value: 15.00 on Dec 7, 2025, +2.50 (+20.0%)",
                "PROGRESS",
                "Reached: Page 120 of 300",
                "LENDING",
                "Lent to: Zoë since Dec 6, 2025",
            ]
        );
        assert!(at(Organised::default()).is_empty());
    }

    #[test]
    fn what_is_missing_or_odd_is_left_out_or_said() {
        let series = |position, total| {
            at(Organised {
                series: Some(InSeries {
                    name: "Saga".into(),
                    position,
                    total,
                }),
                ..Default::default()
            })[1]
                .clone()
        };
        assert_eq!(series(Some(2), None), "Series: Saga, number 2");
        assert_eq!(series(None, Some(3)), "Series: Saga");
        let gone = Organised {
            location: Some(Vec::new()),
            condition: Some("shiny".into()),
            ..Default::default()
        };
        assert_eq!(
            at(gone),
            ["ORGANISED", "Location: No longer in your library"]
        );

        let value = |price_paid, current_value| {
            at(Organised {
                price_paid,
                current_value: Some(current_value),
                ..Default::default()
            })
            .pop()
            .unwrap()
        };
        assert_eq!(value(Some(20.0), 15.0), "Value: 15.00, −5.00 (−25.0%)");
        assert_eq!(value(Some(15.0), 15.0), "Value: 15.00, +0.00 (+0.0%)");
        assert_eq!(
            value(Some(0.0), 15.0),
            "Value: 15.00",
            "no share of nothing"
        );
        assert_eq!(value(None, 15.0), "Value: 15.00");
    }

    #[test]
    fn progress_says_how_far_as_mymediascanner_does() {
        let reached = |current, total, unit: Option<&str>, done| {
            at(Organised {
                started_at: Some(LENT),
                completed_at: done,
                progress_current: current,
                progress_total: total,
                progress_unit: unit.map(String::from),
                ..Default::default()
            })
            .pop()
            .unwrap()
        };
        assert_eq!(
            reached(Some(3), None, Some("episode"), None),
            "Reached: Episode 3"
        );
        assert_eq!(
            reached(None, Some(9), Some("minute"), None),
            "Reached: Started"
        );
        assert_eq!(
            reached(Some(3), Some(9), Some("lap"), None),
            "Reached: Started"
        );
        assert_eq!(
            reached(Some(9), Some(9), Some("chapter"), Some(LENT)),
            "Reached: Completed on Dec 6, 2025"
        );
        // Never started: what was typed before stays unsaid.
        let item = Organised {
            progress_total: Some(300),
            ..Default::default()
        };
        assert!(at(item).is_empty());
    }

    #[test]
    fn a_loan_is_overdue_once_the_day_it_is_due_has_passed() {
        // Midnight of December 20 in Sydney, as MyMediaScanner stores the day that was picked.
        let sydney = TimeZone::fixed(Offset::constant(11));
        let due = 1_766_149_200_000;
        let lent = |now| {
            let item = Organised {
                loans: vec![Loan {
                    borrower: Some("Zoë".into()),
                    lent_at: LENT,
                    due_at: Some(due),
                    returned_at: None,
                }],
                ..Default::default()
            };
            said(&item, now, &sydney).pop().unwrap()
        };
        let line = "Lent to: Zoë since Dec 6, 2025, due Dec 20, 2025";
        assert_eq!(lent(due - 1), line);
        assert_eq!(lent(due + DAY - 1), line, "it is still the day");
        assert_eq!(lent(due + DAY), format!("{line} (1 day overdue)"));
        assert_eq!(lent(due + 9 * DAY), format!("{line} (9 days overdue)"));
        assert_eq!(lent(i64::MAX), line, "a clock that makes no sense");
    }

    #[test]
    fn past_loans_are_listed_and_two_at_once_are_both_said() {
        let loan = |borrower: Option<&str>, days: i64, returned: Option<i64>| Loan {
            borrower: borrower.map(String::from),
            lent_at: LENT + days * DAY,
            due_at: Some(LENT),
            returned_at: returned.map(|days| LENT + days * DAY),
        };
        let item = Organised {
            loans: vec![
                loan(Some("Zoë"), 5, None),
                loan(None, 4, None),
                loan(Some("Ann"), 2, Some(3)),
                loan(Some("Zoë"), 0, Some(1)),
            ],
            ..Default::default()
        };
        assert_eq!(
            at(item),
            [
                "LENDING",
                "Lent to: Zoë since Dec 11, 2025, due Dec 6, 2025\nSomeone unknown since Dec 10, 2025, due Dec 6, 2025",
                "Before: Ann, Dec 8, 2025 – Dec 9, 2025\nZoë, Dec 6, 2025 – Dec 7, 2025",
            ]
        );
    }
}
