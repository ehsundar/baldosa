//! Stats' section of the admin site (ADR-0024): "How it's going". It needs `stats.admin.view` and has no actions.

use bui::{Action, Icon, Screen, SquaresStyle, build::*};
use time::{Date, macros::format_description};

use crate::{
    app::AppState,
    error::ApiError,
    events,
    numbers::{self, Day, Stayed, Wall, Week},
};

pub fn admin_section() -> bui_server::admin::Section {
    bui_server::admin::Section::new(crate::auth::APP, "Stats")
        .icon(Icon::History)
        .entry("How it's going", "/admin", Icon::History)
}

/// Everything on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Numbers {
    pub stayed: Stayed,
    pub up: Week,
    pub down: Week,
    pub people: Week,
    pub visits: Week,
    pub opened: Week,
    pub followed: Week,
    pub days: Vec<Day>,
    pub wall: Option<Wall>,
}

pub async fn build(state: &AppState) -> Result<Screen, ApiError> {
    let (db, shown) = (&state.db, state.config.shown);
    let n = Numbers {
        stayed: numbers::stayed(db, shown.first_days).await?,
        up: numbers::went_up(db).await?,
        down: numbers::came_down(db).await?,
        people: numbers::counted(db, events::NEW_PEOPLE).await?,
        visits: numbers::counted(db, events::WALL_OPENED).await?,
        opened: numbers::counted(db, events::TILE_OPENED).await?,
        followed: numbers::counted(db, events::LINK_FOLLOWED).await?,
        days: numbers::going_up(db, shown.chart_days).await?,
        wall: numbers::wall(db).await?,
    };
    Ok(screen(&n, shown.first_days))
}

/// `/admin/week`: the week's three numbers, for Baldosa's "Today" (ADR-0072).
pub async fn build_week(state: &AppState) -> Result<Screen, ApiError> {
    let db = &state.db;
    Ok(week_screen(
        numbers::went_up(db).await?,
        numbers::came_down(db).await?,
        numbers::counted(db, events::NEW_PEOPLE).await?,
    ))
}

fn week_screen(up: Week, down: Week, people: Week) -> Screen {
    Screen::push("stats_week", "/admin/week")
        .title("This week")
        .body(ui![
            on_the_wall(up, down, people),
            button(
                "How it\u{2019}s going",
                Action::navigate(bui_server::admin::elsewhere(crate::auth::APP, ""))
            )
            .plain(),
        ])
}

fn on_the_wall(up: Week, down: Week, people: Week) -> bui::Stats {
    stats([
        week(up, "tile went up", "tiles went up"),
        week(down, "came down", "came down"),
        week(people, "new person", "new people"),
    ])
}

/// The page (pure).
pub fn screen(n: &Numbers, first_days: i32) -> Screen {
    let mut body = ui![
        section(
            format!("Stayed past their first {first_days} days"),
            stayed(n.stayed, first_days)
        ),
        section(
            "This week",
            ui![
                on_the_wall(n.up, n.down, n.people),
                stats([
                    week(n.visits, "visit to the wall", "visits to the wall"),
                    week(n.opened, "tile opened", "tiles opened"),
                    week(n.followed, "link followed", "links followed"),
                ]),
            ]
        ),
        section("Tiles going up", ui![chart(&n.days)]),
    ];
    if let Some(w) = n.wall {
        let share = percent(w);
        let words = format!("{share}% of tiles are lit");
        body.extend(ui![section(
            "How full the wall is",
            ui![
                squares(words.clone(), share, 100).style(SquaresStyle::Share),
                text(format!("{words}.")),
                caption("Sample tiles are not counted."),
            ]
        )]);
    }
    Screen::root("stats_admin", "/admin")
        .title("How it's going")
        .refresh_on_appear()
        .body(body)
}

/// As many squares as people while they fit on a line or two, else a share of a hundred.
const PEOPLE_AS_SQUARES: i64 = 20;

fn stayed(s: Stayed, first_days: i32) -> Vec<bui::Component> {
    if s.people == 0 {
        return ui![text(format!(
            "Nobody has been here for {first_days} days yet."
        ))];
    }
    let words = format!(
        "{} of the {} {} whose first month has ended.",
        s.stayed,
        s.people,
        if s.people == 1 { "person" } else { "people" }
    );
    let drawn = if s.people <= PEOPLE_AS_SQUARES {
        squares(words.clone(), small(s.stayed), small(s.people)).style(SquaresStyle::Each)
    } else {
        squares(words.clone(), small(s.stayed * 100 / s.people), 100).style(SquaresStyle::Share)
    };
    ui![drawn, text(words)]
}

fn small(n: i64) -> u32 {
    u32::try_from(n).unwrap_or_default()
}

/// Whole per cents; the first lit tile is already more than none.
fn percent(w: Wall) -> u32 {
    let share = small((w.lit * 100 / w.tiles.max(1)).min(100));
    if w.lit > 0 { share.max(1) } else { share }
}

fn week(w: Week, one: &str, many: &str) -> bui::Stat {
    let change = match w.now - w.before {
        0 => "the same as last week".to_owned(),
        d if d > 0 => format!("{d} more than last week"),
        d => format!("{} fewer than last week", -d),
    };
    stat(w.now, if w.now == 1 { one } else { many }).change(change)
}

fn chart(days: &[Day]) -> bui::DayChart {
    let first = days.first().map(|d| short(d.day)).unwrap_or_default();
    day_chart(
        "Tiles going up each day",
        days.iter()
            .map(|d| (long(d.day), u64::try_from(d.tiles).unwrap_or_default())),
        first,
        "Today",
    )
}

fn short(d: Date) -> String {
    d.format(format_description!("[day padding:none] [month repr:long]"))
        .unwrap_or_default()
}

fn long(d: Date) -> String {
    d.format(format_description!(
        "[weekday repr:short] [day padding:none] [month repr:long]"
    ))
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn the_admin_section_is_well_formed() {
        admin_section().check().unwrap();
    }

    fn numbers() -> Numbers {
        let week = Week { now: 1, before: 2 };
        Numbers {
            stayed: Stayed {
                stayed: 3,
                people: 8,
            },
            up: Week { now: 14, before: 8 },
            down: week,
            people: week,
            visits: Week::default(),
            opened: week,
            followed: week,
            days: vec![
                Day {
                    day: date!(2027 - 03 - 16),
                    tiles: 2,
                },
                Day {
                    day: date!(2027 - 03 - 17),
                    tiles: 0,
                },
            ],
            wall: Some(Wall {
                tiles: 1000,
                lit: 620,
            }),
        }
    }

    #[test]
    fn says_how_it_is_going() {
        let s = screen(&numbers(), 30);
        s.validate(&bui::Policy::default()).unwrap();
        let json = serde_json::to_string(&s).unwrap();
        for words in [
            "Stayed past their first 30 days",
            "3 of the 8 people whose first month has ended.",
            "tiles went up",
            "6 more than last week",
            "1 fewer than last week",
            "the same as last week",
            "Tue 16 March",
            "62% of tiles are lit",
        ] {
            assert!(json.contains(words), "{words}");
        }
    }

    #[test]
    fn a_new_wall_has_a_page_too() {
        let n = Numbers {
            stayed: Stayed {
                stayed: 0,
                people: 0,
            },
            wall: None,
            ..numbers()
        };
        let json = serde_json::to_string(&screen(&n, 30)).unwrap();
        assert!(json.contains("Nobody has been here for 30 days yet."));
        assert!(!json.contains("How full"));
    }

    #[test]
    fn one_lit_tile_is_not_nothing() {
        let w = |lit| Wall { tiles: 4096, lit };
        assert_eq!(percent(w(0)), 0);
        assert_eq!(percent(w(1)), 1);
        assert_eq!(percent(w(4096)), 100);
    }
}
