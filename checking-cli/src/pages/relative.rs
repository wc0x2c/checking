//! The Relative page: the telemetry values of the relative overlay, the buddy and warning lists,
//! and the driver table.

use checking_fuel::AppState;
use checking_protocol::DriverInfo;
use gpui::{
    Div, ElementId, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled, div, px,
};
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};

use crate::app::AppModel;
use crate::config::RelativeOverlayConfig;
use crate::relative::relative_gap;
use crate::ui::{
    self, CARD_BACKGROUND_COLOR, CARD_LINE_HEIGHT, Color, DARK_GRAY, GRAY, GREEN,
    HEADER_TEXT_COLOR, LIGHT_GRAY, PANEL_BORDER_COLOR, WHITE, YELLOW, heading, num, text,
};

/// Width of the caption column in the info cards, so that all values start at the same x.
const INFO_LABEL_WIDTH: f32 = 140.0;

/// Height of a buddy list or a warning list. These lists change when cars join and leave the
/// session. Thus they scroll in a box with a fixed size, and the card does not change size.
const LIST_HEIGHT: f32 = 160.0;

/// Height of the driver section. The table and the "no driver data" text both use it, so that the
/// page does not move when telemetry starts.
const DRIVER_SECTION_HEIGHT: f32 = 320.0;

/// Length of a driver name in the tables. A longer name is cut off with "...".
const NAME_CHARS: usize = 20;

const BUDDY_COLOR: Color = Color::rgb(100, 200, 100);
/// The row of the player in the tables.
const PLAYER_COLOR: Color = Color::rgb(100, 255, 100);
const WARNING_COLOR: Color = Color::rgb(255, 150, 150);

/// The driver list that a button on this page changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverList {
    Buddy,
    Warning,
}

impl DriverList {
    fn get(self, config: &RelativeOverlayConfig) -> &Vec<String> {
        match self {
            Self::Buddy => &config.buddy_list,
            Self::Warning => &config.warning_list,
        }
    }

    fn get_mut(self, config: &mut RelativeOverlayConfig) -> &mut Vec<String> {
        match self {
            Self::Buddy => &mut config.buddy_list,
            Self::Warning => &mut config.warning_list,
        }
    }
}

/// Adds a name to a list. A name that is empty or already in the list is not added. Returns true if
/// the list changed.
pub fn add_driver(config: &mut RelativeOverlayConfig, list: DriverList, name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() || list.get(config).iter().any(|n| n == name) {
        return false;
    }
    list.get_mut(config).push(name.to_string());
    true
}

/// Removes a name from a list. Returns true if the list changed.
pub fn remove_driver(config: &mut RelativeOverlayConfig, list: DriverList, name: &str) -> bool {
    let names = list.get_mut(config);
    let before = names.len();
    names.retain(|n| n != name);
    names.len() != before
}

/// A driver name that fits the table column.
pub fn short_name(name: &str) -> String {
    if name.chars().count() > NAME_CHARS {
        let cut: String = name.chars().take(NAME_CHARS - 3).collect();
        format!("{cut}...")
    } else {
        name.to_string()
    }
}

fn info_row(label: &str, value: String) -> Div {
    div()
        .flex()
        .h(px(CARD_LINE_HEIGHT))
        .items_center()
        .child(
            div()
                .w(px(INFO_LABEL_WIDTH))
                .child(text(label.to_string(), 14.0, LIGHT_GRAY)),
        )
        .child(num(value, 14.0, WHITE).font_weight(gpui::FontWeight::BOLD))
}

fn yes_no(value: bool) -> String {
    if value { "Yes" } else { "No" }.to_string()
}

fn card(border: Color) -> Div {
    ui::frame(CARD_BACKGROUND_COLOR, Some((2.0, border)), 16.0)
        .rounded(px(8.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
}

pub fn render(
    state: &AppState,
    config: &RelativeOverlayConfig,
    model: &Entity<AppModel>,
) -> impl IntoElement {
    let frame = &state.latest_frame;
    let info = card(PANEL_BORDER_COLOR)
        .child(heading("Telemetry Frame Info", 18.0, HEADER_TEXT_COLOR).mb(px(4.0)))
        .child(info_row(
            "Player Car Index:",
            frame.player_car_idx.to_string(),
        ))
        .child(info_row("Total Drivers:", frame.drivers.len().to_string()))
        .child(info_row("Session State:", frame.session_state.to_string()))
        .child(info_row("Current Lap:", frame.lap_current.to_string()))
        .child(info_row(
            "Lap Position (0 to 1):",
            format!("{:.3}", frame.lap_dist_pct),
        ))
        .child(info_row(
            "Position:",
            format!("{} (P{} in class)", frame.position, frame.class_position),
        ));

    let config_card = card(PANEL_BORDER_COLOR)
        .child(heading("Relative Overlay Settings", 18.0, HEADER_TEXT_COLOR).mb(px(4.0)))
        .child(info_row("Enabled:", yes_no(config.window.enabled)))
        .child(info_row("Show Minimap:", yes_no(config.show_minimap)))
        .child(info_row(
            "Minimap Mode:",
            format!("{:?}", config.minimap_mode),
        ))
        .child(info_row("Cars to Show:", config.num_positions.to_string()))
        .child(info_row("Buddy List:", config.buddy_list.len().to_string()))
        .child(info_row(
            "Warning List:",
            config.warning_list.len().to_string(),
        ))
        .child(info_row(
            "Window Position:",
            format!("({:.0}, {:.0})", config.window.x, config.window.y),
        ))
        .child(info_row(
            "Window Size:",
            format!("{:.0}x{:.0}", config.window.width, config.window.height),
        ));

    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(heading("Relative & Lap Map Debug", 24.0, HEADER_TEXT_COLOR))
        .child(info)
        .child(config_card)
        .child(render_list_card(DriverList::Buddy, state, config, model))
        .child(render_list_card(DriverList::Warning, state, config, model))
        .child(render_driver_section(state))
        .children(render_relative_calculations(state))
}

fn list_button(
    id: impl Into<ElementId>,
    label: &str,
    model: &Entity<AppModel>,
    change: impl Fn(&mut RelativeOverlayConfig) -> bool + 'static,
) -> Button {
    let model = model.clone();
    Button::new(id)
        .label(label.to_string())
        .small()
        .ghost()
        .on_click(move |_, _, cx| {
            model.update(cx, |model, cx| {
                if change(&mut model.config.relative) {
                    model.save(cx);
                }
            });
        })
}

fn render_list_card(
    list: DriverList,
    state: &AppState,
    config: &RelativeOverlayConfig,
    model: &Entity<AppModel>,
) -> Div {
    let (title, border, mark, mark_color, name_color, add_label) = match list {
        DriverList::Buddy => (
            "Buddy List (Friends)",
            PANEL_BORDER_COLOR,
            "✓",
            BUDDY_COLOR,
            LIGHT_GRAY,
            "+ Add",
        ),
        DriverList::Warning => (
            "⚠ Warning List (Dangerous Drivers)",
            Color::rgb(80, 40, 40),
            "⚠",
            Color::rgb(255, 200, 0),
            WARNING_COLOR,
            "+ Warn",
        ),
    };
    let title_color = match list {
        DriverList::Buddy => BUDDY_COLOR,
        DriverList::Warning => WARNING_COLOR,
    };
    let prefix = match list {
        DriverList::Buddy => "buddy",
        DriverList::Warning => "warning",
    };

    let current = list.get(config).iter().enumerate().map(|(i, name)| {
        let owned = name.clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(text(mark, 14.0, mark_color))
            .child(text(name.clone(), 14.0, name_color))
            .child(list_button(
                (SharedString::from(format!("{prefix}-remove")), i),
                "Remove",
                model,
                move |c| remove_driver(c, list, &owned),
            ))
    });
    // Drivers that are in neither list can be added.
    let candidates = state
        .latest_frame
        .drivers
        .iter()
        .filter(|driver| {
            driver.car_idx != state.latest_frame.player_car_idx && driver.is_pace_car == 0
        })
        .map(DriverInfo::get_user_name)
        .filter(|name| !name.is_empty())
        .filter(|name| !config.buddy_list.contains(name) && !config.warning_list.contains(name))
        .enumerate()
        .map(|(i, name)| {
            let owned = name.clone();
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(list_button(
                    (SharedString::from(format!("{prefix}-add")), i),
                    add_label,
                    model,
                    move |c| add_driver(c, list, &owned),
                ))
                .child(text(name, 11.0, LIGHT_GRAY))
        });

    card(border)
        .child(heading(title, 18.0, title_color).mb(px(4.0)))
        .child(
            div()
                .id(ElementId::Name(format!("{prefix}-list").into()))
                .h(px(LIST_HEIGHT))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .children(current)
                .child(text("Add from current drivers:", 12.0, WHITE).mt(px(4.0)))
                .children(candidates),
        )
}

/// One row of a table with fixed column widths.
fn table_row(widths: &[f32], cells: Vec<Div>) -> Div {
    div().flex().h(px(20.0)).children(
        widths
            .iter()
            .zip(cells)
            .map(|(w, cell)| cell.w(px(*w)).flex_none()),
    )
}

fn render_driver_section(state: &AppState) -> Div {
    let drivers = &state.latest_frame.drivers;
    if drivers.is_empty() {
        let bullet = |s: &str, mark: &str| {
            div()
                .flex()
                .gap(px(6.0))
                .child(text(mark.to_string(), 14.0, GRAY))
                .child(text(s.to_string(), 13.0, LIGHT_GRAY))
        };
        return ui::frame(
            Color::rgb(60, 40, 30),
            Some((2.0, Color::rgb(200, 100, 50))),
            16.0,
        )
        .rounded(px(8.0))
        .h(px(DRIVER_SECTION_HEIGHT))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(heading(
            "⚠ No Driver Data Available",
            18.0,
            Color::rgb(255, 180, 100),
        ))
        .child(text("Possible reasons:", 14.0, LIGHT_GRAY).mt(px(4.0)))
        .child(bullet(
            "iRacing is not running, or you are not in a session",
            "•",
        ))
        .child(bullet(
            "This is not the PC that runs iRacing, and no other PC sends telemetry to it",
            "•",
        ))
        .child(bullet(
            "The app cannot read the driver list. See the Errors page.",
            "•",
        ))
        .child(heading("What to do:", 14.0, Color::rgb(150, 200, 255)).mt(px(4.0)))
        .child(bullet(
            "On the PC that runs iRacing, start this app and join a session",
            "→",
        ))
        .child(bullet(
            "To show the data on a second PC, see the Sender page",
            "→",
        ))
        .child(
            div()
                .flex()
                .gap(px(6.0))
                .mt(px(4.0))
                .child(text("This PC runs:", 14.0, LIGHT_GRAY))
                .child(heading(
                    std::env::consts::OS,
                    14.0,
                    if cfg!(windows) { GREEN } else { YELLOW },
                )),
        )
        .child(
            div()
                .flex()
                .gap(px(6.0))
                .child(text("Driver Count:", 14.0, LIGHT_GRAY))
                .child(heading("0", 14.0, WARNING_COLOR)),
        );
    }

    const WIDTHS: [f32; 10] = [50.0, 170.0, 60.0, 50.0, 50.0, 90.0, 80.0, 80.0, 80.0, 80.0];
    let header = table_row(
        &WIDTHS,
        [
            "Idx", "Name", "Car #", "Pos", "Lap", "Lap Pos", "Est Time", "Best Lap", "Last Lap",
            "Pit Road",
        ]
        .into_iter()
        .map(|h| heading(h, 14.0, WHITE))
        .collect(),
    );
    let player_idx = state.latest_frame.player_car_idx;
    let mut sorted: Vec<_> = drivers.iter().collect();
    sorted.sort_by_key(|d| d.position);
    let lap_time = |t: f32, color: Color| {
        if t > 0.0 {
            num(format!("{t:.2} s"), 14.0, color)
        } else {
            text("N/A", 14.0, DARK_GRAY)
        }
    };
    let rows = sorted.into_iter().map(|d| {
        let color = if d.car_idx == player_idx {
            PLAYER_COLOR
        } else {
            LIGHT_GRAY
        };
        let on_pit = d.on_pit_road == 1;
        table_row(
            &WIDTHS,
            vec![
                num(d.car_idx.to_string(), 14.0, color),
                text(short_name(&d.get_user_name()), 14.0, color),
                text(d.get_car_number(), 14.0, color),
                num(d.position.to_string(), 14.0, color),
                num(d.lap.to_string(), 14.0, color),
                num(format!("{:.3}", d.lap_dist_pct), 14.0, color),
                num(format!("{:.2} s", d.est_time), 14.0, color),
                lap_time(d.lap_best_time, color),
                lap_time(d.lap_last_time, color),
                text(
                    if on_pit { "YES" } else { "NO" },
                    14.0,
                    if on_pit {
                        Color::rgb(255, 200, 100)
                    } else {
                        color
                    },
                ),
            ],
        )
    });

    card(PANEL_BORDER_COLOR)
        .h(px(DRIVER_SECTION_HEIGHT))
        .child(
            heading(
                format!("Driver Data ({} drivers)", drivers.len()),
                18.0,
                HEADER_TEXT_COLOR,
            )
            .mb(px(4.0)),
        )
        .child(header)
        .child(
            div()
                .id("driver-table")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(rows),
        )
}

fn render_relative_calculations(state: &AppState) -> Option<Div> {
    let frame = &state.latest_frame;
    if frame.drivers.is_empty() {
        return None;
    }
    let Some(player) = frame
        .drivers
        .iter()
        .find(|d| d.car_idx == frame.player_car_idx)
    else {
        return Some(
            ui::frame(CARD_BACKGROUND_COLOR, None, 40.0)
                .rounded(px(8.0))
                .flex()
                .justify_center()
                .child(text(
                    "Player not found in driver data",
                    18.0,
                    Color::rgb(255, 100, 100),
                )),
        );
    };

    let mut rows: Vec<_> = frame
        .drivers
        .iter()
        .map(|d| (d, relative_gap(player, d)))
        .collect();
    // The cars in front are first, as in the relative overlay.
    rows.sort_by(|(_, a), (_, b)| b.time_delta.total_cmp(&a.time_delta));

    const WIDTHS: [f32; 6] = [50.0, 150.0, 60.0, 100.0, 100.0, 100.0];
    let header = table_row(
        &WIDTHS,
        ["Idx", "Name", "Car #", "Lap Diff", "Time Gap", "Track Pos"]
            .into_iter()
            .map(|h| heading(h, 14.0, WHITE))
            .collect(),
    );
    let body = rows.into_iter().map(|(d, gap)| {
        let time_delta = gap.time_delta;
        let color = if d.car_idx == player.car_idx {
            PLAYER_COLOR
        } else if time_delta < 0.0 {
            Color::rgb(255, 150, 150) // Behind.
        } else {
            Color::rgb(150, 150, 255) // Ahead.
        };
        table_row(
            &WIDTHS,
            vec![
                num(d.car_idx.to_string(), 14.0, color),
                text(short_name(&d.get_user_name()), 14.0, color),
                text(d.get_car_number(), 14.0, color),
                num(format!("{:+}", gap.lap_diff), 14.0, color),
                num(format!("{time_delta:+.2} s"), 14.0, color),
                num(format!("{:.3}", d.lap as f32 + d.lap_dist_pct), 14.0, color),
            ],
        )
    });

    Some(
        card(PANEL_BORDER_COLOR)
            .child(
                heading(
                    "Relative Calculations (from player perspective)",
                    18.0,
                    HEADER_TEXT_COLOR,
                )
                .mb(px(4.0)),
            )
            .child(info_row(
                "Player Track Position:",
                format!("{:.3}", player.lap as f32 + player.lap_dist_pct),
            ))
            .child(info_row(
                "Player Est Time:",
                format!("{:.2} s", player.est_time),
            ))
            .child(header.mt(px(8.0)))
            .children(body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_driver_trims_and_skips_duplicates() {
        let mut config = RelativeOverlayConfig::default();
        assert!(add_driver(&mut config, DriverList::Buddy, "  Max  "));
        assert!(!add_driver(&mut config, DriverList::Buddy, "Max"));
        assert!(!add_driver(&mut config, DriverList::Buddy, "   "));
        assert_eq!(config.buddy_list, vec!["Max".to_string()]);
        assert!(config.warning_list.is_empty());
    }

    #[test]
    fn remove_driver_removes_only_that_name() {
        let mut config = RelativeOverlayConfig::default();
        add_driver(&mut config, DriverList::Warning, "A");
        add_driver(&mut config, DriverList::Warning, "B");
        assert!(remove_driver(&mut config, DriverList::Warning, "A"));
        assert!(!remove_driver(&mut config, DriverList::Warning, "A"));
        assert_eq!(config.warning_list, vec!["B".to_string()]);
    }

    #[test]
    fn short_name_cuts_long_names() {
        assert_eq!(short_name("Short Name"), "Short Name");
        assert_eq!(
            short_name("A Very Long Driver Name Here"),
            "A Very Long Drive..."
        );
        assert_eq!(
            short_name("A Very Long Driver Name Here").chars().count(),
            NAME_CHARS
        );
        // A name with characters of more than one byte does not split a character.
        assert_eq!(
            short_name("Ääääääääääääääääääääää").chars().count(),
            NAME_CHARS
        );
    }
}
