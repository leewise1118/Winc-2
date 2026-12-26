use super::*;
use chrono::{Datelike, Days, Months, NaiveDate};

fn cells(day: NaiveDate) -> (NaiveDate, u32) {
    let first = day.with_day(1).unwrap();
    let next = first.checked_add_months(Months::new(1)).unwrap_or(first);
    let monday = first
        .checked_sub_days(Days::new(first.weekday().num_days_from_monday().into()))
        .unwrap_or(first);
    let weeks = ((next - monday).num_days() as u32).div_ceil(7);
    (monday, weeks)
}

impl Ui<'_, '_> {
    pub(super) fn calendar(
        &mut self,
        area: Rect,
        date: &str,
        data: &State,
        jump: fn(String) -> Act,
    ) -> f32 {
        let p = self.p;
        let today = chrono::Local::now().date_naive();
        let day = date.parse::<NaiveDate>().unwrap_or(today);
        let (monday, weeks) = cells(day);
        let x = area.x;
        let y = area.y + 18.;
        let w = area.w;
        let end = area.right();
        self.title(
            x + 5.,
            y,
            w - 104.,
            14.,
            &format!("{} 年 {} 月", day.year(), day.month()),
        );
        if let Some(prev) = day.checked_sub_months(Months::new(1)) {
            self.tool(end - 78., y, Icon::ChevronLeft, jump(prev.to_string()));
        }
        self.link(row(end - 64., y, 36., 28.), "今天", jump(today.to_string()));
        if let Some(next) = day.checked_add_months(Months::new(1)) {
            self.tool(end - 14., y, Icon::ChevronRight, jump(next.to_string()));
        }
        let step = w / 7.;
        for (i, label) in ["一", "二", "三", "四", "五", "六", "日"]
            .iter()
            .enumerate()
        {
            self.centered(
                row(x + i as f32 * step, y + 33., step, 28.),
                label,
                p.text_muted,
            );
        }
        let days: std::collections::HashSet<_> = data
            .activities
            .iter()
            .filter_map(|a| (a.day.get(..7) == date.get(..7)).then_some(a.day.as_str()))
            .collect();
        for n in 0..weeks * 7 {
            let Some(d) = monday.checked_add_days(Days::new(n.into())) else {
                continue;
            };
            let label = d.to_string();
            let r = row(
                x + (n % 7) as f32 * step,
                y + 65. + (n / 7) as f32 * 31.,
                step,
                29.,
            );
            let hover = self.hit(r, jump(label.clone()));
            let c = if d == day {
                self.fill(r.inset(1.5, 1.5), 7., p.accent_fill);
                p.text_on_accent
            } else {
                if hover {
                    self.fill(r.inset(1., 1.), 7., p.hover);
                }
                if d == today {
                    p.accent
                } else if d.month() != day.month() {
                    p.text_dim
                } else if n % 7 >= 5 {
                    p.text_muted
                } else {
                    p.text
                }
            };
            self.centered(r, &d.day().to_string(), c);
            if days.contains(label.as_str()) && d != day {
                self.fill(
                    Rect::new(center(r).0 - 1.5, r.bottom() - 5.5, 3., 3.),
                    1.5,
                    p.accent,
                );
            }
        }
        y + 65. + weeks as f32 * 31.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn covers_six_rows_and_leap_months() {
        let (monday, rows) = cells(NaiveDate::from_ymd_opt(2026, 8, 11).unwrap());
        assert_eq!(monday.to_string(), "2026-07-27");
        assert_eq!(rows, 6);
        assert_eq!(cells(NaiveDate::from_ymd_opt(2024, 2, 29).unwrap()).1, 5);
    }
}
