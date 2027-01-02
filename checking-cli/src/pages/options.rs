//! The Options page: which overlays show, the fuel strategy settings, the relative and pedal
//! overlay settings, the weight jacker buttons and the overlay sizes.
//!
//! Each change goes into the config at once and is saved. A slider saves when the user releases it,
//! so that a drag does not write the file at each step.

use gpui::{
    AppContext as _, Context, Div, Entity, IntoElement, ParentElement, SharedString, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::Disableable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::radio::{Radio, RadioGroup};
use gpui_component::slider::{Slider, SliderEvent, SliderState, SliderValue};

use super::MainView;
use super::relative::{DriverList, add_driver, remove_driver};
use crate::app::AppModel;
use crate::config::{MinimapMode, OverlayConfig};
use crate::overlay::OverlayKind;
use crate::ui::{
    self, CAUTION_TEXT_COLOR, Color, GRAY, LIGHT_BLUE, LIGHT_GRAY, WHITE, heading, num, text,
};
use crate::weight_jacker;

const UNLOCKED_COLOR: Color = Color::rgb(150, 255, 150);
const LOCKED_COLOR: Color = Color::rgb(255, 150, 150);
const SLIDER_WIDTH: f32 = 260.0;
const CAPTION_WIDTH: f32 = 180.0;

/// A config value that a slider shows and changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    ExtraLiters,
    FuelTankPct,
    RelativePositions,
    PedalHistory,
    WeightJackerJoystick,
    WeightJackerUp,
    WeightJackerDown,
    WeightJackerPresses,
    WeightJackerDelay,
    RelativeWidth,
    RelativeHeight,
    PedalWidth,
    PedalHeight,
}

impl Setting {
    /// The range, the step and the unit of the slider.
    pub fn scale(self) -> (f32, f32, f32, &'static str) {
        let joysticks = weight_jacker::MAX_JOYSTICK as f32;
        let buttons = weight_jacker::MAX_BUTTON as f32;
        match self {
            Self::ExtraLiters => (0.0, 5.0, 0.1, " L"),
            Self::FuelTankPct => (50.0, 100.0, 1.0, "%"),
            Self::RelativePositions => (3.0, 15.0, 2.0, ""),
            Self::PedalHistory => (5.0, 60.0, 5.0, " seconds"),
            Self::WeightJackerJoystick => (1.0, joysticks, 1.0, ""),
            Self::WeightJackerUp | Self::WeightJackerDown => (1.0, buttons, 1.0, ""),
            Self::WeightJackerPresses => (1.0, 20.0, 1.0, ""),
            Self::WeightJackerDelay => (0.0, 500.0, 1.0, " ms"),
            Self::RelativeWidth | Self::RelativeHeight | Self::PedalWidth | Self::PedalHeight => {
                (100.0, 800.0, 1.0, " px")
            }
        }
    }

    pub fn read(self, config: &OverlayConfig) -> f32 {
        let wj = &config.weight_jacker;
        match self {
            Self::ExtraLiters => config.extra_liters,
            Self::FuelTankPct => config.fuel_tank_pct.unwrap_or(100.0),
            Self::RelativePositions => config.relative.num_positions as f32,
            Self::PedalHistory => config.pedal.history_seconds,
            Self::WeightJackerJoystick => wj.joystick as f32,
            Self::WeightJackerUp => wj.up_button as f32,
            Self::WeightJackerDown => wj.down_button as f32,
            Self::WeightJackerPresses => wj.presses as f32,
            Self::WeightJackerDelay => wj.delay_ms as f32,
            Self::RelativeWidth => config.relative.window.width,
            Self::RelativeHeight => config.relative.window.height,
            Self::PedalWidth => config.pedal.window.width,
            Self::PedalHeight => config.pedal.window.height,
        }
    }

    /// Writes `value` into the config. The value is first put on the step and in the range of the
    /// slider.
    pub fn write(self, config: &mut OverlayConfig, value: f32) {
        let (min, max, step, _) = self.scale();
        let value = (min + ((value - min) / step).round() * step).clamp(min, max);
        let count = value.round() as u32;
        let wj = &mut config.weight_jacker;
        match self {
            Self::ExtraLiters => config.extra_liters = value,
            // 100% is the full tank from telemetry, so the config keeps no value for it.
            Self::FuelTankPct => {
                config.fuel_tank_pct = ((value - 100.0).abs() >= 0.1).then_some(value)
            }
            Self::RelativePositions => config.relative.num_positions = count as usize,
            Self::PedalHistory => config.pedal.history_seconds = value,
            Self::WeightJackerJoystick => wj.joystick = count,
            Self::WeightJackerUp => wj.up_button = count,
            Self::WeightJackerDown => wj.down_button = count,
            Self::WeightJackerPresses => wj.presses = count,
            Self::WeightJackerDelay => wj.delay_ms = count,
            Self::RelativeWidth => config.relative.window.width = value,
            Self::RelativeHeight => config.relative.window.height = value,
            Self::PedalWidth => config.pedal.window.width = value,
            Self::PedalHeight => config.pedal.window.height = value,
        }
    }

    /// The value text next to the slider.
    pub fn display(self, config: &OverlayConfig) -> String {
        let (_, _, step, unit) = self.scale();
        let value = self.read(config);
        if step < 1.0 {
            format!("{value:.1}{unit}")
        } else {
            format!("{value:.0}{unit}")
        }
    }
}

const ALL_SETTINGS: [Setting; 13] = [
    Setting::ExtraLiters,
    Setting::FuelTankPct,
    Setting::RelativePositions,
    Setting::PedalHistory,
    Setting::WeightJackerJoystick,
    Setting::WeightJackerUp,
    Setting::WeightJackerDown,
    Setting::WeightJackerPresses,
    Setting::WeightJackerDelay,
    Setting::RelativeWidth,
    Setting::RelativeHeight,
    Setting::PedalWidth,
    Setting::PedalHeight,
];

pub struct OptionsPage {
    model: Entity<AppModel>,
    sliders: Vec<(Setting, Entity<SliderState>)>,
    buddy_input: Entity<InputState>,
    warning_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl OptionsPage {
    pub fn new(model: Entity<AppModel>, window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let config = model.read(cx).config.clone();
        let mut subscriptions = Vec::new();

        let sliders = ALL_SETTINGS
            .iter()
            .map(|&setting| {
                let (min, max, step, _) = setting.scale();
                let state = cx.new(|_| {
                    SliderState::new()
                        .min(min)
                        .max(max)
                        .step(step)
                        .default_value(setting.read(&config))
                });
                let model = model.clone();
                subscriptions.push(cx.subscribe(&state, move |_, _, event: &SliderEvent, cx| {
                    let (value, release) = match event {
                        SliderEvent::Change(value) => (value, false),
                        SliderEvent::Release(value) => (value, true),
                    };
                    let SliderValue::Single(value) = *value else {
                        return;
                    };
                    model.update(cx, |model, cx| {
                        setting.write(&mut model.config, value);
                        if release {
                            model.save(cx);
                        } else {
                            cx.notify();
                        }
                    });
                }));
                (setting, state)
            })
            .collect();

        let mut input = |list: DriverList, cx: &mut Context<MainView>| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder("Driver name"));
            let model = model.clone();
            subscriptions.push(cx.subscribe_in(
                &state,
                window,
                move |_, input, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        submit_name(&model, input, list, window, cx);
                    }
                },
            ));
            state
        };
        let buddy_input = input(DriverList::Buddy, cx);
        let warning_input = input(DriverList::Warning, cx);

        Self {
            model,
            sliders,
            buddy_input,
            warning_input,
            _subscriptions: subscriptions,
        }
    }

    /// The slider of a setting. The slider moves to the config value when something else changed it,
    /// for example the resize corner of an overlay.
    fn slider(
        &self,
        setting: Setting,
        config: &OverlayConfig,
        disabled: bool,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) -> Div {
        let Some((_, state)) = self.sliders.iter().find(|(s, _)| *s == setting) else {
            return div();
        };
        let value = setting.read(config);
        let shown = match state.read(cx).value() {
            SliderValue::Single(v) => v,
            SliderValue::Range(_, v) => v,
        };
        if (shown - value).abs() > f32::EPSILON {
            state.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .w(px(SLIDER_WIDTH))
                    .child(Slider::new(state).disabled(disabled)),
            )
            .child(num(
                setting.display(config),
                14.0,
                if disabled { GRAY } else { WHITE },
            ))
    }

    fn row(
        &self,
        caption: &str,
        setting: Setting,
        config: &OverlayConfig,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) -> Div {
        caption_row(caption, self.slider(setting, config, false, window, cx))
    }

    pub fn render(
        &self,
        config: &OverlayConfig,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(heading("Options", 24.0, WHITE))
            .child(text(
                "Set the overlay windows and the fuel strategy. The app saves each change immediately.",
                14.0,
                GRAY,
            ))
            .child(self.render_overlays(config))
            .child(self.render_fuel_strategy(config, window, cx))
            .child(self.render_relative(config, window, cx))
            .child(ui::section(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(heading("Pedal Overlay", 18.0, LIGHT_BLUE))
                    .child(self.row(
                        "History Duration:",
                        Setting::PedalHistory,
                        config,
                        window,
                        cx,
                    ))
                    .child(note(
                        "The number of seconds of pedal inputs that the graph shows.",
                    )),
            ))
            .child(self.render_weight_jacker(config, window, cx))
            .child(self.render_dimensions(config, window, cx))
            .child(self.render_updates(config))
            .child(render_config_location())
    }

    fn render_updates(&self, config: &OverlayConfig) -> impl IntoElement {
        let model = self.model.clone();
        ui::section(
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(heading("Updates", 18.0, LIGHT_BLUE))
                .child(caption_row(
                    "Check at Start:",
                    Checkbox::new("check-for-updates")
                        .checked(config.check_for_updates)
                        .on_click(move |checked: &bool, _, cx| {
                            let checked = *checked;
                            model.update(cx, |model, cx| {
                                model.update_config(cx, |c| c.check_for_updates = checked)
                            });
                        }),
                ))
                .child(note(
                    "At each start, the app asks GitHub for the latest release. If it is newer, a \
                     button at the right of the tabs opens its page. The app does not install it.",
                )),
        )
    }

    fn render_overlays(&self, config: &OverlayConfig) -> impl IntoElement {
        let locked = config.locked;
        let model = self.model.clone();
        let lock_button = Button::new("lock")
            .label(if locked { "Unlock" } else { "Lock" })
            .on_click(move |_, _, cx| model.update(cx, |model, cx| model.set_locked(!locked, cx)));
        let lock_note = if locked {
            text(
                "Locked. You cannot move or resize the overlays. They show only while the app gets data.",
                12.0,
                LOCKED_COLOR,
            )
        } else {
            text(
                "Unlocked. Drag an overlay to move it.",
                12.0,
                UNLOCKED_COLOR,
            )
        };

        let checkboxes = OverlayKind::ALL.iter().enumerate().map(|(i, &kind)| {
            let model = self.model.clone();
            div()
                .flex()
                .items_center()
                .h(px(28.0))
                .px(px(8.0))
                .when(i % 2 == 0, |row| row.bg(WHITE.faded(0.03)))
                .child(div().w(px(220.0)).child(text(kind.title(), 14.0, WHITE)))
                .child(
                    Checkbox::new(("overlay-enabled", i))
                        .checked(kind.window_config(config).enabled)
                        .on_click(move |checked: &bool, _, cx| {
                            let checked = *checked;
                            model.update(cx, |model, cx| {
                                model.set_overlay_enabled(kind, checked, cx)
                            });
                        }),
                )
        });

        let model = self.model.clone();
        ui::section(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(heading("Overlay Windows", 18.0, LIGHT_BLUE))
                .child(text(
                    "An overlay is a small window on top of the game. Run iRacing in a window or \
                     borderless, because an overlay does not show on top of a full-screen game.",
                    13.0,
                    LIGHT_GRAY,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(heading("Overlay Positions:", 15.0, WHITE))
                        .child(lock_button)
                        .child(lock_note),
                )
                .child(
                    div()
                        .flex()
                        .px(px(8.0))
                        .child(div().w(px(220.0)).child(heading("Overlay", 15.0, WHITE)))
                        .child(heading("Enabled", 15.0, WHITE)),
                )
                .children(checkboxes)
                .child(
                    div().flex().child(
                        Button::new("reset-positions")
                            .label("Reset All Positions and Sizes")
                            .on_click(move |_, _, cx| {
                                model.update(cx, |model, cx| model.reset_positions(cx))
                            }),
                    ),
                ),
        )
    }

    fn render_fuel_strategy(
        &self,
        config: &OverlayConfig,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) -> impl IntoElement {
        ui::section(
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(heading("Fuel Strategy", 18.0, LIGHT_BLUE))
                .child(text("These settings change all fuel values in the app.", 13.0, LIGHT_GRAY))
                .child(self.row("Fuel Reserve:", Setting::ExtraLiters, config, window, cx))
                .child(note(
                    "Fuel to keep in the car at the finish. The Fuel to Add values and the pit window \
                     include it, so a larger reserve gives more fuel to add.",
                ))
                .child(self.row("Fuel Tank %:", Setting::FuelTankPct, config, window, cx))
                .child(note(
                    "The part of the tank that the race lets you fill. At 100%, the app uses the tank \
                     capacity from telemetry. The app does not save this value, so set it again \
                     after each start.",
                )),
        )
    }

    fn render_relative(
        &self,
        config: &OverlayConfig,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) -> impl IntoElement {
        let relative = &config.relative;
        let show_model = self.model.clone();
        let mode_model = self.model.clone();
        let mode_index = match relative.minimap_mode {
            MinimapMode::Relative => 0,
            MinimapMode::Absolute => 1,
        };

        ui::section(
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(heading("Relative Overlay", 18.0, LIGHT_BLUE))
                .child(caption_row(
                    "Show Minimap:",
                    Checkbox::new("show-minimap")
                        .checked(relative.show_minimap)
                        .on_click(move |checked: &bool, _, cx| {
                            let checked = *checked;
                            show_model.update(cx, |model, cx| {
                                model.update_config(cx, |c| c.relative.show_minimap = checked)
                            });
                        }),
                ))
                .child(caption_row(
                    "Minimap Mode:",
                    RadioGroup::vertical("minimap-mode")
                        .selected_index(Some(mode_index))
                        .child(Radio::new("minimap-relative").label("Relative (your car in the center)"))
                        .child(Radio::new("minimap-absolute").label("Absolute (start/finish line in the center)"))
                        .on_click(move |index: &usize, _, cx| {
                            let mode = if *index == 0 {
                                MinimapMode::Relative
                            } else {
                                MinimapMode::Absolute
                            };
                            mode_model.update(cx, |model, cx| {
                                model.update_config(cx, |c| c.relative.minimap_mode = mode)
                            });
                        }),
                ))
                .child(self.row(
                    "Number of cars to show:",
                    Setting::RelativePositions,
                    config,
                    window,
                    cx,
                ))
                .child(note("The overlay shows fewer cars if its window is too low for them."))
                .child(div().h(px(1.0)).bg(Color::gray(60)))
                .child(self.render_driver_list(DriverList::Buddy, config))
                .child(note("You can also edit the lists in overlay_config.toml. Close the app first, because it writes the file."))
                .child(div().h(px(1.0)).bg(Color::gray(60)))
                .child(self.render_driver_list(DriverList::Warning, config)),
        )
    }

    fn render_driver_list(&self, list: DriverList, config: &OverlayConfig) -> impl IntoElement {
        let (title, description, empty, names, color, input) = match list {
            DriverList::Buddy => (
                "Buddy List",
                "The relative overlay highlights these drivers in green. Type the name as iRacing shows it.",
                "No buddies added yet",
                &config.relative.buddy_list,
                UNLOCKED_COLOR,
                &self.buddy_input,
            ),
            DriverList::Warning => (
                "⚠ Warning List",
                "The relative overlay highlights these drivers in red. Type the name as iRacing shows it.",
                "No drivers added yet",
                &config.relative.warning_list,
                LOCKED_COLOR,
                &self.warning_input,
            ),
        };
        let prefix = match list {
            DriverList::Buddy => "buddy",
            DriverList::Warning => "warning",
        };
        let entries = names.iter().enumerate().map(|(i, name)| {
            let model = self.model.clone();
            let owned = name.clone();
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(text(format!("• {name}"), 13.0, color))
                .child(
                    Button::new((SharedString::from(format!("{prefix}-options-remove")), i))
                        .label("Remove")
                        .ghost()
                        .on_click(move |_, _, cx| {
                            model.update(cx, |model, cx| {
                                if remove_driver(&mut model.config.relative, list, &owned) {
                                    model.save(cx);
                                }
                            })
                        }),
                )
        });
        let model = self.model.clone();
        let add_input = input.clone();

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(heading(title, 15.0, color))
            .child(text(description, 13.0, LIGHT_GRAY))
            .when(names.is_empty(), |d| d.child(note(empty)))
            .children(entries)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(text("Add driver name:", 14.0, WHITE))
                    .child(div().w(px(240.0)).child(Input::new(input)))
                    .child(
                        Button::new(format!("{prefix}-options-add"))
                            .label("Add")
                            .on_click(move |_, window, cx| {
                                submit_name(&model, &add_input, list, window, cx)
                            }),
                    ),
            )
    }

    fn render_weight_jacker(
        &self,
        config: &OverlayConfig,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) -> impl IntoElement {
        let model = self.model.clone();
        ui::section(
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(heading("Weight Jacker", 18.0, LIGHT_BLUE))
                .child(caption_row(
                    "Enabled:",
                    Checkbox::new("weight-jacker-enabled")
                        .checked(config.weight_jacker.enabled)
                        .on_click(move |checked: &bool, _, cx| {
                            let checked = *checked;
                            model.update(cx, |model, cx| model.update_config(cx, |c| c.weight_jacker.enabled = checked));
                        }),
                ))
                .child(self.row("Joystick:", Setting::WeightJackerJoystick, config, window, cx))
                .child(self.row("Up button:", Setting::WeightJackerUp, config, window, cx))
                .child(self.row("Down button:", Setting::WeightJackerDown, config, window, cx))
                .child(self.row("Key presses:", Setting::WeightJackerPresses, config, window, cx))
                .child(self.row("Delay:", Setting::WeightJackerDelay, config, window, cx))
                .child(note(
                    "One press of a wheel button sends the up or down arrow key the set number of times. \
                     The joystick and button numbers are the same as in AutoHotkey and Pulover Macro \
                     Creator: 2Joy8 is joystick 2, button 8. The app sends the keys only while iRacing has the focus. \
                     This works only on Windows.",
                )),
        )
    }

    fn render_dimensions(
        &self,
        config: &OverlayConfig,
        window: &mut Window,
        cx: &mut Context<MainView>,
    ) -> impl IntoElement {
        let locked = config.locked;
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(heading("Overlay Sizes", 18.0, LIGHT_BLUE))
            .child(if locked {
                text(
                    "⚠ Unlock the overlays at the top of this page to change the sizes",
                    13.0,
                    CAUTION_TEXT_COLOR,
                )
            } else {
                text(
                    "Set the width and the height, or drag the corner of the overlay.",
                    13.0,
                    LIGHT_GRAY,
                )
            })
            .child(note(
                "The Laps Remaining, Fuel to Add and Laps Left overlays have a fixed size.",
            ));

        for (kind, width, height) in [
            (
                OverlayKind::Relative,
                Setting::RelativeWidth,
                Setting::RelativeHeight,
            ),
            (
                OverlayKind::Pedal,
                Setting::PedalWidth,
                Setting::PedalHeight,
            ),
        ] {
            let name = kind.title();
            let model = self.model.clone();
            let defaults = kind.window_config(&OverlayConfig::default()).clone();
            section = section
                .child(div().h(px(1.0)).bg(Color::gray(60)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(heading(name, 15.0, if locked { GRAY } else { WHITE }))
                        .child(
                            Button::new(format!("reset-size-{name}"))
                                .label("Reset Size")
                                .disabled(locked)
                                .on_click(move |_, _, cx| {
                                    let (w, h) = (defaults.width, defaults.height);
                                    model.update(cx, |model, cx| {
                                        model.update_config(cx, |c| {
                                            let window = kind.window_config_mut(c);
                                            window.width = w;
                                            window.height = h;
                                        })
                                    });
                                }),
                        ),
                )
                .child(caption_row(
                    "Width:",
                    self.slider(width, config, locked, window, cx),
                ))
                .child(caption_row(
                    "Height:",
                    self.slider(height, config, locked, window, cx),
                ));
        }
        ui::section(section)
    }
}

/// Adds the name in `input` to a list, saves the config and clears the input.
fn submit_name(
    model: &Entity<AppModel>,
    input: &Entity<InputState>,
    list: DriverList,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let name = input.read(cx).value().to_string();
    let added = model.update(cx, |model, cx| {
        let added = add_driver(&mut model.config.relative, list, &name);
        if added {
            model.save(cx);
        }
        added
    });
    if added {
        input.update(cx, |input, cx| input.set_value("", window, cx));
    }
}

fn caption_row(caption: &str, content: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .child(
            div()
                .w(px(CAPTION_WIDTH))
                .child(text(caption.to_string(), 14.0, WHITE)),
        )
        .child(content)
}

fn note(content: &str) -> Div {
    text(content.to_string(), 12.0, GRAY).italic()
}

fn render_config_location() -> impl IntoElement {
    let path = OverlayConfig::config_path();
    let dir = path
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| ".".into());
    ui::section(
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(heading("Configuration Location", 18.0, LIGHT_BLUE))
            .child(text(
                format!("Config file: {}", path.display()),
                13.0,
                LIGHT_GRAY,
            ))
            .child(
                div().flex().child(
                    Button::new("open-config")
                        .label("Open Config Folder")
                        .on_click(move |_, _, _| {
                            if let Err(e) = crate::open_file_location(&dir) {
                                log::error!("Failed to open config location: {e}");
                            }
                        }),
                ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use bolero::check;

    use super::*;
    use crate::testing::floats;

    #[test]
    fn fuel_tank_at_100_percent_keeps_no_value() {
        let mut config = OverlayConfig::default();
        Setting::FuelTankPct.write(&mut config, 80.0);
        assert_eq!(config.fuel_tank_pct, Some(80.0));
        Setting::FuelTankPct.write(&mut config, 100.0);
        assert_eq!(config.fuel_tank_pct, None);
        assert_eq!(Setting::FuelTankPct.read(&config), 100.0);
    }

    #[test]
    fn write_snaps_to_the_step() {
        let mut config = OverlayConfig::default();
        Setting::RelativePositions.write(&mut config, 6.2);
        assert_eq!(config.relative.num_positions, 7);
        Setting::ExtraLiters.write(&mut config, 1.234);
        assert!((config.extra_liters - 1.2).abs() < 1e-4);
    }

    #[test]
    fn display_uses_the_unit() {
        let config = OverlayConfig::default();
        assert_eq!(Setting::ExtraLiters.display(&config), "0.5 L");
        assert_eq!(Setting::PedalHistory.display(&config), "20 seconds");
        assert_eq!(Setting::WeightJackerDelay.display(&config), "50 ms");
    }

    /// A value that the slider writes is in its range and reads back as the same value.
    #[test]
    fn write_then_read_stays_in_range() {
        check!()
            .with_generator((0usize..ALL_SETTINGS.len(), floats(-1000.0f32, 2000.0)))
            .cloned()
            .for_each(|(index, value)| {
                let setting = ALL_SETTINGS[index];
                let (min, max, _, _) = setting.scale();
                let mut config = OverlayConfig::default();
                setting.write(&mut config, value);
                let read = setting.read(&config);
                assert!(
                    read >= min - 1e-3 && read <= max + 1e-3,
                    "{setting:?}: {read}"
                );
                let mut again = config.clone();
                setting.write(&mut again, read);
                assert!((setting.read(&again) - read).abs() < 1e-3);
            });
    }
}
