//! The Bars page: a grid of all front and rear anti-roll bar settings, and sliders that select one.

use gpui::{
    AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use gpui_component::button::Button;
use gpui_component::slider::{Slider, SliderEvent, SliderState, SliderValue};

use super::MainView;
use crate::app::AppModel;
use crate::arb::{ArbConfig, ArbPreset, ArbSetting, Balance, BarPosition, PRESETS};
use crate::ui::{self, Color, GRAY, LIGHT_BLUE, LIGHT_GRAY, WHITE, heading, num, text};

const CELL_WIDTH: f32 = 84.0;
const CELL_HEIGHT: f32 = 72.0;
const CELL_GAP: f32 = 4.0;
/// Width of the column with the front bar positions.
const ROW_HEADER_WIDTH: f32 = 56.0;
const CAPTION_WIDTH: f32 = 130.0;
const SLIDER_WIDTH: f32 = 240.0;
/// If the space beside the grid is narrower than this, the settings go below the grid.
const MIN_SETTINGS_WIDTH: f32 = 360.0;

/// Push steps at which a cell gets its full color.
const FULL_COLOR_STEPS: i32 = 5;

/// One of the two bars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bar {
    Front,
    Rear,
}

impl Bar {
    fn position(self, setting: ArbSetting) -> BarPosition {
        match self {
            Self::Front => setting.front,
            Self::Rear => setting.rear,
        }
    }

    fn set_position(self, setting: &mut ArbSetting, position: BarPosition) {
        match self {
            Self::Front => setting.front = position,
            Self::Rear => setting.rear = position,
        }
    }
}

pub struct BarsPage {
    model: Entity<AppModel>,
    front_slider: Entity<SliderState>,
    rear_slider: Entity<SliderState>,
    _subscriptions: [Subscription; 2],
}

impl BarsPage {
    pub fn new(model: Entity<AppModel>, cx: &mut Context<MainView>) -> Self {
        let selected = model.read(cx).config.arb.selected;
        let mut slider = |bar: Bar| {
            let state = cx.new(|_| {
                SliderState::new()
                    .min(BarPosition::MIN.into())
                    .max(BarPosition::MAX.into())
                    .step(1.0)
                    .default_value(f32::from(bar.position(selected).get()))
            });
            let model = model.clone();
            let subscription = cx.subscribe(&state, move |_, _, event: &SliderEvent, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                let position = BarPosition::clamped(slider_value(*value).round() as i64);
                model.update(cx, |model, cx| {
                    bar.set_position(&mut model.config.arb.selected, position);
                    // A drag must not write the file at each step.
                    match event {
                        SliderEvent::Change(_) => cx.notify(),
                        SliderEvent::Release(_) => model.save(cx),
                    }
                });
            });
            (state, subscription)
        };
        let (front_slider, front_subscription) = slider(Bar::Front);
        let (rear_slider, rear_subscription) = slider(Bar::Rear);
        Self {
            model,
            front_slider,
            rear_slider,
            _subscriptions: [front_subscription, rear_subscription],
        }
    }

    pub fn render(
        &self,
        config: ArbConfig,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(24.0))
            .child(self.render_grid(config))
            .child(
                div()
                    .flex_1()
                    .min_w(px(MIN_SETTINGS_WIDTH))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(self.render_selection(config, window, cx))
                    .child(self.render_presets()),
            )
    }

    fn render_grid(&self, config: ArbConfig) -> impl IntoElement {
        let column_headers = BarPosition::all().map(|rear| {
            div().w(px(CELL_WIDTH)).flex().justify_center().child(num(
                rear.get().to_string(),
                16.0,
                LIGHT_GRAY,
            ))
        });
        let rows = BarPosition::all().map(|front| {
            div()
                .flex()
                .items_center()
                .gap(px(CELL_GAP))
                .child(
                    div()
                        .w(px(ROW_HEADER_WIDTH))
                        .flex()
                        .justify_center()
                        .child(num(front.get().to_string(), 16.0, LIGHT_GRAY)),
                )
                .children(
                    BarPosition::all()
                        .map(|rear| self.render_cell(ArbSetting { front, rear }, config)),
                )
        });

        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(CELL_GAP))
            .child(
                div()
                    .pl(px(ROW_HEADER_WIDTH + CELL_GAP))
                    .flex()
                    .justify_center()
                    .child(heading("RARB (rear)", 14.0, LIGHT_BLUE)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(CELL_GAP))
                    .child(
                        div()
                            .w(px(ROW_HEADER_WIDTH))
                            .flex()
                            .justify_center()
                            .child(heading("FARB", 14.0, LIGHT_BLUE)),
                    )
                    .children(column_headers),
            )
            .children(rows)
            .child(
                div()
                    .pl(px(ROW_HEADER_WIDTH + CELL_GAP))
                    .child(note(
                        "For the Dallara IR18 on ovals. Other cars have different bars.",
                    ))
                    .child(note("★: your neutral setting. Blue: push. Red: loose."))
                    .child(note("Roll: roll stiffness, from 2 (soft) to 12 (stiff).")),
            )
    }

    fn render_cell(&self, setting: ArbSetting, config: ArbConfig) -> impl IntoElement {
        let model = self.model.clone();
        let steps = setting.push_steps(config.neutral);
        let is_selected = setting == config.selected;
        let star = if setting == config.neutral {
            "★ "
        } else {
            ""
        };
        div()
            .id(format!(
                "arb-{}-{}",
                setting.front.get(),
                setting.rear.get()
            ))
            .w(px(CELL_WIDTH))
            .h(px(CELL_HEIGHT))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .bg(cell_color(steps))
            // All cells have the border, so that a selection does not move the text.
            .border(px(3.0))
            .border_color(if is_selected { WHITE } else { WHITE.faded(0.0) })
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                model.update(cx, |model, cx| {
                    model.update_config(cx, |c| c.arb.selected = setting)
                });
            })
            .child(
                num(format!("{star}{}", signed(steps)), 16.0, WHITE).font_weight(FontWeight::BOLD),
            )
            .child(text(Balance::from_push_steps(steps).label(), 11.0, WHITE))
            .child(num(
                format!("Roll {}", setting.roll_stiffness()),
                11.0,
                LIGHT_GRAY,
            ))
    }

    fn render_selection(
        &self,
        config: ArbConfig,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) -> impl IntoElement {
        let selected = config.selected;
        let steps = selected.push_steps(config.neutral);
        let balance = Balance::from_push_steps(steps);
        let model = self.model.clone();
        ui::section(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(heading(
                    format!(
                        "FARB {} / RARB {}",
                        selected.front.get(),
                        selected.rear.get()
                    ),
                    20.0,
                    WHITE,
                ))
                .child(slider_row(
                    "FARB (front)",
                    &self.front_slider,
                    selected.front,
                    window,
                    cx,
                ))
                .child(slider_row(
                    "RARB (rear)",
                    &self.rear_slider,
                    selected.rear,
                    window,
                    cx,
                ))
                .child(value_row(
                    "Balance",
                    format!("{} ({})", balance.label(), signed(steps)),
                ))
                .child(value_row(
                    "Roll stiffness",
                    format!(
                        "{} of {}",
                        selected.roll_stiffness(),
                        ArbSetting::MAX_ROLL_STIFFNESS
                    ),
                ))
                .child(value_row("Tire to watch", balance.tire_at_risk()))
                .child(
                    div().child(
                        Button::new("arb-set-neutral")
                            .label("Set as neutral")
                            .on_click(move |_, _, cx| {
                                model.update(cx, |model, cx| {
                                    model.update_config(cx, |c| c.arb.neutral = c.arb.selected)
                                });
                            }),
                    ),
                )
                .child(note(
                    "Select the setting where your car feels neutral, and then click the button. \
                     Set it again for a different track or setup.",
                )),
        )
    }

    fn render_presets(&self) -> impl IntoElement {
        let row = |preset: &'static ArbPreset| {
            let model = self.model.clone();
            let setting = preset.setting;
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div().w(px(CAPTION_WIDTH)).flex_none().child(
                        Button::new(format!("arb-preset-{}", preset.name))
                            .label(preset.name)
                            .on_click(move |_, _, cx| {
                                model.update(cx, |model, cx| {
                                    model.update_config(cx, |c| c.arb.selected = setting)
                                });
                            }),
                    ),
                )
                .child(num(
                    format!("{}/{}", setting.front.get(), setting.rear.get()),
                    14.0,
                    WHITE,
                ))
                .child(text(preset.detail, 13.0, LIGHT_GRAY).flex_1().min_w_0())
        };
        ui::section(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(heading("Starting points", 18.0, LIGHT_BLUE))
                .child(text(
                    "To remove push, raise RARB before you lower FARB in most setups. The car then \
                     stays flatter.",
                    13.0,
                    WHITE,
                ))
                .children(PRESETS.iter().map(row))
                .child(note(
                    "If the setup has no rear bar, RARB does nothing. The size of each step is an \
                     estimate.",
                )),
        )
    }
}

fn slider_value(value: SliderValue) -> f32 {
    match value {
        SliderValue::Single(value) | SliderValue::Range(_, value) => value,
    }
}

/// A slider that also follows `position` when a click on the grid or on a preset changed it.
fn slider_row(
    caption: &str,
    slider: &Entity<SliderState>,
    position: BarPosition,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> Div {
    let value = f32::from(position.get());
    if (slider_value(slider.read(cx).value()) - value).abs() > f32::EPSILON {
        slider.update(cx, |slider, cx| slider.set_value(value, window, cx));
    }
    caption_row(caption)
        .child(div().w(px(SLIDER_WIDTH)).child(Slider::new(slider)))
        .child(num(position.get().to_string(), 16.0, WHITE))
}

fn value_row(caption: &str, value: impl Into<gpui::SharedString>) -> Div {
    caption_row(caption).child(num(value, 14.0, WHITE))
}

fn caption_row(caption: &str) -> Div {
    div().flex().items_center().gap(px(12.0)).child(
        div()
            .w(px(CAPTION_WIDTH))
            .flex_none()
            .child(text(caption.to_string(), 14.0, LIGHT_GRAY)),
    )
}

/// The steps with a sign, and zero without one.
fn signed(steps: i32) -> String {
    if steps == 0 {
        "0".to_string()
    } else {
        format!("{steps:+}")
    }
}

fn note(content: &str) -> Div {
    text(content.to_string(), 12.0, GRAY).italic()
}

/// Gray at neutral, more blue for each step toward push and more red for each step toward loose.
fn cell_color(push_steps: i32) -> Color {
    const PUSH: (u8, u8, u8) = (30, 100, 200);
    const LOOSE: (u8, u8, u8) = (190, 45, 45);
    const NEUTRAL: (u8, u8, u8) = (58, 60, 66);
    let end = if push_steps > 0 { PUSH } else { LOOSE };
    let fraction = push_steps.abs().min(FULL_COLOR_STEPS) as f32 / FULL_COLOR_STEPS as f32;
    let mix = |from: u8, to: u8| {
        (f32::from(from) + (f32::from(to) - f32::from(from)) * fraction).round() as u8
    };
    Color::rgb(
        mix(NEUTRAL.0, end.0),
        mix(NEUTRAL.1, end.1),
        mix(NEUTRAL.2, end.2),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_color_goes_from_red_through_gray_to_blue() {
        assert_eq!(cell_color(0), Color::rgb(58, 60, 66));
        assert_eq!(cell_color(5), Color::rgb(30, 100, 200));
        assert_eq!(cell_color(-5), Color::rgb(190, 45, 45));
        // A neutral cell near a corner gives up to 10 steps.
        assert_eq!(cell_color(-10), cell_color(-5));
    }

    #[test]
    fn signed_has_no_sign_at_zero() {
        assert_eq!([-2, 0, 3].map(signed), ["-2", "0", "+3"]);
    }

    #[test]
    fn each_slider_changes_its_own_bar() {
        let mut setting = ArbSetting::new(2, 3);
        Bar::Front.set_position(&mut setting, BarPosition::clamped(5));
        assert_eq!(setting, ArbSetting::new(5, 3));
        Bar::Rear.set_position(&mut setting, BarPosition::clamped(1));
        assert_eq!(setting, ArbSetting::new(5, 1));
        assert_eq!(Bar::Front.position(setting).get(), 5);
        assert_eq!(Bar::Rear.position(setting).get(), 1);
    }
}
