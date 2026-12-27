use std::collections::{BTreeMap, BTreeSet};

use ferrocull_core::media::{DateSelection, Item};
use iced::{
    Element, Fill,
    widget::{Button, Space, column, lazy, row, text},
};
use jiff::tz::TimeZone;

use crate::{
    kit,
    messages::filters::Message,
    theme::{Surface, spacing},
};

type DateCounts = BTreeMap<i16, BTreeMap<i8, BTreeMap<i8, usize>>>;

fn date_counts(items: &[Item]) -> DateCounts {
    let mut counts: DateCounts = BTreeMap::new();
    let time_zone = TimeZone::system();

    for item in items {
        let local = time_zone.to_datetime(item.capture_time.second);
        *counts
            .entry(local.year())
            .or_default()
            .entry(local.month())
            .or_default()
            .entry(local.day())
            .or_default() += 1;
    }

    counts
}

const fn month_name(month: i8) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => unreachable!(),
    }
}

fn ordered_keys<K: Copy, V>(map: &BTreeMap<K, V>, ascending: bool) -> Vec<K> {
    if ascending {
        map.keys().copied().collect()
    } else {
        map.keys().rev().copied().collect()
    }
}

/// Cache key for `lazy` — stores actual values for exact equality (no hash collisions).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    /// Monotonic counter — bumped on any item change. O(1) instead of O(n) hash.
    item_version: u64,
    selected_date: Option<DateSelection>,
    expanded_years: BTreeSet<i16>,
    expanded_months: BTreeSet<(i16, i8)>,
    ascending: bool,
}

pub(crate) fn date_tree<'a>(
    items: &'a [Item],
    item_version: u64,
    selected_date: Option<DateSelection>,
    expanded_years: &'a BTreeSet<i16>,
    expanded_months: &'a BTreeSet<(i16, i8)>,
    ascending: bool,
) -> Element<'a, Message> {
    let key = CacheKey {
        item_version,
        selected_date,
        expanded_years: expanded_years.clone(),
        expanded_months: expanded_months.clone(),
        ascending,
    };

    let exp_years = expanded_years.clone();
    let exp_months = expanded_months.clone();

    lazy(key, move |_| {
        let counts = date_counts(items);

        if counts.is_empty() {
            return Element::from(kit::inset(kit::note("No dates available")));
        }

        let mut rows: Vec<Element<'static, Message>> = Vec::new();

        for year in ordered_keys(&counts, ascending) {
            let months = &counts[&year];
            let year_total: usize = months.values().flat_map(BTreeMap::values).sum();
            let is_expanded = exp_years.contains(&year);
            let is_selected = selected_date == Some(DateSelection::year_only(year));

            let fold = kit::fold(is_expanded).on_press(Message::YearExpanded(year));
            rows.push(
                date_row(0, Some(fold), year.to_string(), year_total, is_selected)
                    .on_press(Message::DateToggled(DateSelection::year_only(year)))
                    .into(),
            );

            if is_expanded {
                push_month_rows(
                    &mut rows,
                    months,
                    year,
                    selected_date,
                    &exp_months,
                    ascending,
                );
            }
        }

        let sort_toggle = kit::icon(
            if ascending {
                crate::icons::sort_ascending()
            } else {
                crate::icons::sort_descending()
            },
            false,
        )
        .on_press(Message::DateSortToggled);
        let header = kit::inset(
            row![
                kit::heading("Filter by Date"),
                Space::new().width(Fill),
                sort_toggle,
            ]
            .align_y(iced::Alignment::Center),
        )
        .padding(iced::padding::left(spacing::SM));

        Element::from(column![header, column(rows)].spacing(spacing::XS))
    })
    .into()
}

fn push_month_rows(
    rows: &mut Vec<Element<'static, Message>>,
    months: &BTreeMap<i8, BTreeMap<i8, usize>>,
    year: i16,
    selected_date: Option<DateSelection>,
    exp_months: &BTreeSet<(i16, i8)>,
    ascending: bool,
) {
    for month in ordered_keys(months, ascending) {
        let days = &months[&month];
        let month_count: usize = days.values().sum();
        let is_expanded = exp_months.contains(&(year, month));
        let is_selected = selected_date == Some(DateSelection::year_month(year, month));

        let fold = kit::fold(is_expanded).on_press(Message::MonthExpanded(year, month));
        rows.push(
            date_row(
                1,
                Some(fold),
                month_name(month).to_owned(),
                month_count,
                is_selected,
            )
            .on_press(Message::DateToggled(DateSelection::year_month(year, month)))
            .into(),
        );

        if is_expanded {
            for day in ordered_keys(days, ascending) {
                let count = days[&day];
                let is_day_selected =
                    selected_date == Some(DateSelection::year_month_day(year, month, day));

                rows.push(
                    date_row(2, None, day.to_string(), count, is_day_selected)
                        .on_press(Message::DateToggled(DateSelection::year_month_day(
                            year, month, day,
                        )))
                        .into(),
                );
            }
        }
    }
}

/// One date of the tree with the number of files under it. `depth` counts the
/// levels above it.
fn date_row(
    depth: u8,
    fold: Option<Button<'static, Message>>,
    label: String,
    count: usize,
    is_selected: bool,
) -> Button<'static, Message> {
    const INDENT: f32 = 16.0;
    // Brings a year's chevron in line with the text of the panel.
    const LEFT: f32 = 3.0;

    let fold = fold.map_or_else(|| Space::new().width(kit::FOLD).into(), Element::from);
    let content = row![
        fold,
        text(label).size(kit::TEXT),
        Space::new().width(Fill),
        text(count.to_string()).size(kit::SMALL),
    ]
    .spacing(spacing::XS)
    .align_y(iced::Alignment::Center);
    kit::list_row(content, is_selected, Surface::Sheet).padding(iced::Padding {
        left: LEFT + INDENT * f32::from(depth),
        right: spacing::SM,
        ..iced::Padding::ZERO
    })
}

#[cfg(test)]
mod tests {
    use iced::Size;

    use super::{Message, date_row};
    use crate::{
        headless::{pixels, renderer},
        theme::tokens,
    };

    #[test]
    fn only_the_selected_date_takes_full_ink() {
        let ground = tokens().sheet;
        let secondary = tokens().ink_secondary.into_rgba8()[0];
        let mut renderer = renderer();
        let mut brightest = |is_selected| {
            let row = date_row(0, None, "2026".to_owned(), 12, is_selected)
                .on_press(Message::MonthExpanded(2026, 1));
            let pixel = pixels(&mut renderer, row, Size::new(200.0, 24.0), ground);
            (0..200)
                .flat_map(|x| (0..24).map(move |y| (x, y)))
                .map(|(x, y)| pixel(x, y)[0])
                .max()
        };

        assert!(brightest(false) <= Some(secondary));
        assert!(brightest(true) > Some(secondary));
    }
}
