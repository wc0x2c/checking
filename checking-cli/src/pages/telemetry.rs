//! The Telemetry page: the ride height and the tire temperatures on each lap of an iRacing recording,
//! and the dips. A dip is a ride height of 0 mm or less.
//!
//! A recording has up to 200 MB. The page reads it on the background executor and prepares the chart
//! one time for each selected lap. A frame then draws only the prepared values.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use checking_iracingio::ibt::{MissingRideHeight, Recording, RecordingFile, Sample};
use checking_iracingio::ride_height::{DIP_HEIGHT_MM, LapRideHeight};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Div, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Task, UniformList, UniformListScrollHandle, Window, div, px, uniform_list,
};
use gpui_component::button::Button;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::select::{SearchableVec, Select, SelectEvent, SelectItem, SelectState};

use crate::app::AppModel;
use crate::config::OverlayConfig;
use crate::ui::lap_trace::{
    CORNERS, DIP_COLOR, LapTrace, LapTraceChart, by_corner, millimeters_text,
};
use crate::ui::{self, Color, GRAY, HEADER_TEXT_COLOR, LIGHT_GRAY, WHITE, heading, num, text};

const FILE_SELECT_WIDTH: f32 = 520.0;
const ROW_HEIGHT: f32 = 24.0;
/// The page fills the window. If the window is too low for this height, the page scrolls.
/// At this height, the table shows approximately 10 laps.
const MIN_PAGE_HEIGHT: f32 = 956.0;
const CHART_CARD_HEIGHT: f32 = 556.0;

const CHART_BACKGROUND_COLOR: Color = Color::rgb(25, 25, 30);
const CHART_STROKE_COLOR: Color = Color::rgb(60, 60, 70);
const SELECTED_ROW_COLOR: Color = Color::rgb(35, 65, 105);
const HOVERED_ROW_COLOR: Color = Color::rgb(45, 50, 60);

const LAP_WIDTH: f32 = 50.0;
const TIME_WIDTH: f32 = 80.0;
const DIPS_WIDTH: f32 = 40.0;
const LOWEST_WIDTH: f32 = 52.0;
const TIRE_WIDTH: f32 = 44.0;
const BAR_WIDTH: f32 = 64.0;
const WEIGHT_JACKER_WIDTH: f32 = 104.0;

/// Why the page cannot list recordings.
#[derive(Clone, Debug, PartialEq, Eq)]
enum FolderProblem {
    /// The system has no documents folder, and the config has no telemetry folder.
    NoDefault,
    Missing(PathBuf),
    Unreadable(PathBuf),
    Empty(PathBuf),
}

impl FolderProblem {
    /// Says what happened and what to do. `config_path` is the file with the folder setting.
    fn message(&self, config_path: &Path) -> String {
        let change_folder = format!(
            "To use a different folder, close this app and set telemetry_folder in {}.",
            config_path.display()
        );
        match self {
            Self::NoDefault => format!("Cannot find your documents folder. {change_folder}"),
            Self::Missing(folder) => format!(
                "Cannot find the folder {}. In iRacing, push Alt+L in the car to start a \
                 recording, and then click Refresh. {change_folder}",
                folder.display()
            ),
            Self::Unreadable(folder) => format!(
                "Cannot read the folder {}. Make sure that you can open it, and then click \
                 Refresh. {change_folder}",
                folder.display()
            ),
            Self::Empty(folder) => format!(
                "There are no recordings in {}. In iRacing, push Alt+L in the car to start a \
                 recording, and then click Refresh. {change_folder}",
                folder.display()
            ),
        }
    }
}

/// The folder from the config, or the folder where iRacing puts its recordings. An empty path in the
/// config is the default folder.
fn telemetry_folder(configured: Option<PathBuf>, documents: Option<PathBuf>) -> Option<PathBuf> {
    configured
        .filter(|folder| !folder.as_os_str().is_empty())
        .or_else(|| Some(documents?.join("iRacing").join("telemetry")))
}

/// Lists the recordings, with the newest one first. The list always has one or more files.
fn list_recordings(folder: Option<PathBuf>) -> Result<Vec<RecordingFile>, FolderProblem> {
    let folder = folder.ok_or(FolderProblem::NoDefault)?;
    if !folder.is_dir() {
        return Err(FolderProblem::Missing(folder));
    }
    match RecordingFile::list(&folder) {
        Ok(files) if files.is_empty() => Err(FolderProblem::Empty(folder)),
        Ok(files) => Ok(files),
        Err(e) => {
            log::error!("Cannot list the recordings in {}: {e:#}", folder.display());
            Err(FolderProblem::Unreadable(folder))
        }
    }
}

/// The file to read after the list changed: a new recording, or else the file that the user
/// selected.
fn file_to_read(
    files_before: &[RecordingFile],
    files_after: &[RecordingFile],
    selected: Option<&Path>,
) -> Option<PathBuf> {
    let newest = &files_after.first()?.path;
    let has_new_recording = files_before.first().is_none_or(|file| file.path != *newest);
    let selected = selected.filter(|path| files_after.iter().any(|file| file.path == *path));
    match selected {
        Some(selected) if !has_new_recording => Some(selected.to_path_buf()),
        _ => Some(newest.clone()),
    }
}

/// A recording in the drop-down list.
#[derive(Clone)]
struct FileItem(PathBuf);

impl SelectItem for FileItem {
    type Value = PathBuf;

    fn title(&self) -> SharedString {
        file_label(&self.0).into()
    }

    fn value(&self) -> &PathBuf {
        &self.0
    }
}

type FileList = SearchableVec<FileItem>;

fn file_label(path: &Path) -> String {
    path.file_stem()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// The lowest and the highest value as whole numbers, or one number if they are the same.
fn range_text(values: impl Iterator<Item = f32>) -> String {
    let range =
        values
            .map(|value| value.round() as i32)
            .fold(None, |range: Option<(i32, i32)>, value| {
                let (low, high) = range.unwrap_or((value, value));
                Some((low.min(value), high.max(value)))
            });
    match range {
        None => "-".to_string(),
        Some((low, high)) if low == high => low.to_string(),
        Some((low, high)) => format!("{low} to {high}"),
    }
}

/// The mean as a whole number. Values that are not finite do not count.
fn mean_text(values: impl Iterator<Item = f32>) -> String {
    let (sum, count) = values
        .filter(|value| value.is_finite())
        .fold((0.0, 0), |(sum, count), value| {
            (sum + f64::from(value), count + 1)
        });
    ui::dash_or(count > 0, || format!("{:.0}", sum / f64::from(count)))
}

fn lap_time_text(seconds: f64) -> String {
    let hundredths = (seconds * 100.0).round() as i64;
    let minutes = hundredths / 6000;
    let seconds = (hundredths % 6000) as f64 / 100.0;
    if minutes > 0 {
        format!("{minutes}:{seconds:05.2}")
    } else {
        format!("{seconds:.2} s")
    }
}

/// A corner without valid heights has NaN as its lowest height.
fn lowest_text(height_mm: f32) -> String {
    ui::dash_or(!height_mm.is_nan(), || millimeters_text(height_mm.into()))
}

/// The message for a file that the page cannot read. iRacing probably locks the newest file until
/// the recording stops. `error` is `None` if the file has no samples.
fn unreadable_file_message(label: &str, is_newest: bool, error: Option<&anyhow::Error>) -> String {
    if error.is_some_and(|error| error.is::<MissingRideHeight>()) {
        format!(
            "{label} has no ride heights, because iRacing does not record them for this car. \
             Select a recording of a different car."
        )
    } else if is_newest {
        format!(
            "Cannot read {label}. iRacing possibly records to it now. Leave the car or push Alt+L \
             to stop the recording, and then click Refresh."
        )
    } else {
        format!(
            "Cannot read {label}. The file is damaged or has no telemetry. Select a different recording."
        )
    }
}

fn dips_text(count: usize) -> String {
    match count {
        0 => "No dips".to_string(),
        1 => "1 dip".to_string(),
        count => format!("{count} dips"),
    }
}

/// One row of the lap table.
struct LapRow {
    ride_height: LapRideHeight,
    front_bar: String,
    rear_bar: String,
    weight_jacker: String,
    /// The mean surface temperature of each tire, in °C.
    tires: [String; 4],
}

impl LapRow {
    fn new(ride_height: LapRideHeight, samples: &[Sample]) -> Self {
        Self {
            ride_height,
            front_bar: range_text(samples.iter().filter_map(|s| s.front_bar)),
            rear_bar: range_text(samples.iter().filter_map(|s| s.rear_bar)),
            weight_jacker: range_text(samples.iter().filter_map(|s| s.weight_jacker)),
            tires: std::array::from_fn(|corner| {
                mean_text(samples.iter().filter_map(|sample| {
                    Some(by_corner(sample.tire_temperature_c?)[corner].mean())
                }))
            }),
        }
    }
}

fn total_dips(lap: &LapRideHeight) -> usize {
    by_corner(lap.dips).iter().sum()
}

/// The index of the lap with the most dips. If laps have the same number of dips, it is the one
/// where the car is lowest.
fn worst_lap<'a>(laps: impl Iterator<Item = &'a LapRideHeight>) -> Option<usize> {
    let lowest = |lap: &LapRideHeight| {
        by_corner(lap.lowest_mm)
            .into_iter()
            .fold(f32::INFINITY, f32::min)
    };
    laps.enumerate()
        .min_by(|(_, a), (_, b)| {
            total_dips(b)
                .cmp(&total_dips(a))
                .then(lowest(a).total_cmp(&lowest(b)))
        })
        .map(|(index, _)| index)
}

/// The lap on the chart.
struct SelectedLap {
    index: usize,
    trace: Arc<LapTrace>,
}

/// A recording with its laps.
struct LoadedRecording {
    recording: Recording,
    laps: Vec<LapRow>,
    /// `None` when the recording has no full lap.
    selected: Option<SelectedLap>,
}

impl LoadedRecording {
    /// This is slow. Do not call it on the UI thread.
    fn read(path: &Path) -> anyhow::Result<Self> {
        Ok(Self::new(Recording::read(path)?))
    }

    fn new(recording: Recording) -> Self {
        let laps: Vec<LapRow> = LapRideHeight::all(&recording)
            .into_iter()
            .map(|lap| {
                let samples = &recording.samples[lap.samples.clone()];
                LapRow::new(lap, samples)
            })
            .collect();
        let worst = worst_lap(laps.iter().map(|lap| &lap.ride_height));
        let mut loaded = Self {
            recording,
            laps,
            selected: None,
        };
        if let Some(index) = worst {
            loaded.select_lap(index);
        }
        loaded
    }

    fn select_lap(&mut self, index: usize) {
        let samples = self.laps[index].ride_height.samples.clone();
        self.selected = LapTrace::new(&self.recording.samples[samples]).map(|trace| SelectedLap {
            index,
            trace: Arc::new(trace),
        });
    }
}

enum Content {
    /// A message in place of the chart, for example while the page reads a file.
    Message(SharedString),
    Loaded(Box<LoadedRecording>),
}

pub struct TelemetryPage {
    model: Entity<AppModel>,
    files: Vec<RecordingFile>,
    selected_file: Option<PathBuf>,
    file_select: Entity<SelectState<FileList>>,
    content: Content,
    lap_scroll: UniformListScrollHandle,
    /// The last read, or `None` before the tab opens for the first time. A new read replaces it,
    /// and gpui then drops the result of the old one.
    read_task: Option<Task<()>>,
    _file_select_subscription: Subscription,
}

impl TelemetryPage {
    pub fn new(model: Entity<AppModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let no_files = FileList::new(Vec::new());
        let file_select =
            cx.new(|cx| SelectState::new(no_files, None, window, cx).searchable(true));
        let file_select_subscription = cx.subscribe(
            &file_select,
            |page, _, event: &SelectEvent<FileList>, cx| {
                if let SelectEvent::Confirm(Some(path)) = event {
                    page.read_file(path.clone(), cx);
                }
            },
        );
        Self {
            model,
            files: Vec::new(),
            selected_file: None,
            file_select,
            content: Content::Message("".into()),
            lap_scroll: UniformListScrollHandle::new(),
            read_task: None,
            _file_select_subscription: file_select_subscription,
        }
    }

    /// Reads the newest recording when the tab opens for the first time.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_task.is_none() {
            self.refresh(window, cx);
        }
    }

    /// Shows a recording as if it was in the file `file_name`.
    #[cfg(all(test, feature = "screenshots"))]
    pub fn show_recording(
        &mut self,
        file_name: &str,
        recording: Recording,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = PathBuf::from(file_name);
        self.files = vec![RecordingFile {
            path: path.clone(),
            modified: std::time::SystemTime::UNIX_EPOCH,
        }];
        self.update_file_select(Some(&path), window, cx);
        self.selected_file = Some(path);
        self.content = Content::Loaded(Box::new(LoadedRecording::new(recording)));
        cx.notify();
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let configured = self.model.read(cx).config.telemetry_folder.clone();
        let folder = telemetry_folder(configured, dirs::document_dir());
        self.content = Content::Message("Reading the folder ...".into());
        self.read_task = Some(cx.spawn_in(window, async move |page, cx| {
            let listed = cx
                .background_spawn(async move { list_recordings(folder) })
                .await;
            // The update fails only when the window is closed.
            let _ = page.update_in(cx, |page, window, cx| page.show_files(listed, window, cx));
        }));
        cx.notify();
    }

    fn show_files(
        &mut self,
        listed: Result<Vec<RecordingFile>, FolderProblem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match listed {
            Ok(files) => {
                let path = file_to_read(&self.files, &files, self.selected_file.as_deref());
                self.files = files;
                self.update_file_select(path.as_ref(), window, cx);
                if let Some(path) = path {
                    self.read_file(path, cx);
                }
            }
            Err(problem) => {
                self.files.clear();
                self.selected_file = None;
                self.update_file_select(None, window, cx);
                let message = problem.message(&OverlayConfig::config_path());
                self.content = Content::Message(message.into());
            }
        }
        cx.notify();
    }

    fn update_file_select(
        &self,
        selected: Option<&PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items: Vec<FileItem> = self
            .files
            .iter()
            .map(|file| FileItem(file.path.clone()))
            .collect();
        self.file_select.update(cx, |select, cx| {
            select.set_items(FileList::new(items), window, cx);
            match selected {
                Some(path) => select.set_selected_value(path, window, cx),
                None => select.set_selected_index(None, window, cx),
            }
        });
    }

    fn read_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.selected_file = Some(path.clone());
        self.content = Content::Message(format!("Reading {} ...", file_label(&path)).into());
        let is_newest = self.files.first().is_some_and(|file| file.path == path);
        self.read_task = Some(cx.spawn(async move |page, cx| {
            let label = file_label(&path);
            let read = cx
                .background_spawn(async move {
                    LoadedRecording::read(&path)
                        .inspect_err(|e| log::error!("Cannot read {}: {e:#}", path.display()))
                })
                .await;
            let _ = page.update(cx, |page, cx| {
                page.content = match read {
                    Ok(loaded) if !loaded.recording.samples.is_empty() => {
                        Content::Loaded(Box::new(loaded))
                    }
                    read => {
                        let message =
                            unreadable_file_message(&label, is_newest, read.err().as_ref());
                        Content::Message(message.into())
                    }
                };
                page.scroll_to_selected_lap();
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn scroll_to_selected_lap(&self) {
        if let Content::Loaded(loaded) = &self.content
            && let Some(selected) = &loaded.selected
        {
            self.lap_scroll
                .scroll_to_item(selected.index, ScrollStrategy::Center);
        }
    }

    fn render_files(&self, cx: &mut Context<Self>) -> Div {
        ui::section(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .child(
                    div().w(px(FILE_SELECT_WIDTH)).flex_none().child(
                        Select::new(&self.file_select)
                            .placeholder("No recordings")
                            .search_placeholder("Search for a track or a date"),
                    ),
                )
                .child(self.render_recording_info())
                .child(
                    div().flex_none().child(
                        Button::new("telemetry-refresh")
                            .label("Refresh")
                            .on_click(cx.listener(|page, _, window, cx| page.refresh(window, cx))),
                    ),
                ),
        )
    }

    fn render_recording_info(&self) -> Div {
        let info = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_baseline()
            .gap(px(16.0));
        let Content::Loaded(loaded) = &self.content else {
            return info;
        };
        let setup = if loaded.recording.is_fixed_setup {
            "Fixed setup"
        } else {
            "Open setup"
        };
        info.child(
            heading(loaded.recording.track_name.clone(), 18.0, HEADER_TEXT_COLOR)
                .min_w_0()
                .truncate(),
        )
        .child(text(setup, 14.0, LIGHT_GRAY).flex_none())
    }

    fn render_lap_list(&self, loaded: &LoadedRecording, cx: &mut Context<Self>) -> Div {
        let list = uniform_list(
            "telemetry-laps",
            loaded.laps.len(),
            cx.processor(|page, rows: Range<usize>, _, cx| {
                let Content::Loaded(loaded) = &page.content else {
                    return Vec::new();
                };
                rows.map(|index| render_lap_row(loaded, index, cx))
                    .collect()
            }),
        )
        .track_scroll(&self.lap_scroll)
        .size_full();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(render_table_header())
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(scroll_area(list, &self.lap_scroll)),
            )
    }
}

impl Render for TelemetryPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .h_full()
            .min_h(px(MIN_PAGE_HEIGHT))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(self.render_files(cx));
        let loaded = match &self.content {
            Content::Message(message) => return page.child(render_message(message.clone())),
            Content::Loaded(loaded) => loaded,
        };
        let Some(selected) = &loaded.selected else {
            return page.child(render_message(
                "This recording has no full lap at speed. Drive one or more full laps while \
                 iRacing records, and then click Refresh."
                    .into(),
            ));
        };
        page.child(render_chart(&loaded.laps[selected.index], selected))
            .child(text(
                format!(
                    "A dip is a ride height of {DIP_HEIGHT_MM:.0} mm or less. The car is very low \
                     there, but {DIP_HEIGHT_MM:.0} mm is not a confirmed contact point."
                ),
                12.0,
                GRAY,
            ))
            .child(self.render_lap_list(loaded, cx))
    }
}

fn render_message(message: SharedString) -> Div {
    ui::section(
        div()
            .h(px(CHART_CARD_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .child(
                text(message, 16.0, LIGHT_GRAY)
                    .max_w(px(760.0))
                    .text_center(),
            ),
    )
}

fn render_chart(lap: &LapRow, selected: &SelectedLap) -> Div {
    let dips = total_dips(&lap.ride_height);
    let values = [
        format!("Lap {}", lap.ride_height.lap),
        lap_time_text(lap.ride_height.lap_time_s),
        format!("FARB {}", lap.front_bar),
        format!("RARB {}", lap.rear_bar),
        format!("Weight jacker {}", lap.weight_jacker),
    ];
    let legend_item = |name: &'static str, color: Color| {
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(div().w(px(14.0)).h(px(3.0)).bg(color))
            .child(text(name, 12.0, LIGHT_GRAY))
    };
    ui::frame(
        CHART_BACKGROUND_COLOR,
        Some((1.0, CHART_STROKE_COLOR)),
        12.0,
    )
    .rounded(px(8.0))
    .h(px(CHART_CARD_HEIGHT))
    .flex()
    .flex_col()
    .child(
        div()
            .flex()
            .flex_wrap()
            .justify_between()
            .gap_x(px(20.0))
            .mb(px(4.0))
            .child(
                div()
                    .flex()
                    .gap(px(20.0))
                    .children(values.map(|value| num(value, 14.0, WHITE)))
                    .child(num(
                        dips_text(dips),
                        14.0,
                        if dips > 0 { DIP_COLOR } else { LIGHT_GRAY },
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(px(16.0))
                    .children(CORNERS.map(|corner| legend_item(corner.name, corner.color)))
                    .child(legend_item("Dip", DIP_COLOR)),
            ),
    )
    .child(
        LapTraceChart {
            id: "lap-trace".into(),
            trace: selected.trace.clone(),
        }
        .render(),
    )
}

/// A list with a scroll bar.
///
/// gpui sends a turn of the mouse wheel to each scroll area below the cursor. Stop it here, so that
/// the page does not move with the list.
fn scroll_area(list: UniformList, scroll: &UniformListScrollHandle) -> Div {
    div()
        .relative()
        .size_full()
        .child(list)
        .vertical_scrollbar(scroll)
        .on_scroll(|_, _, cx| cx.stop_propagation())
}

fn selectable_row(id: impl Into<gpui::ElementId>, is_selected: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .map(|row| {
            if is_selected {
                row.bg(SELECTED_ROW_COLOR)
            } else {
                row.hover(|style| style.bg(HOVERED_ROW_COLOR))
            }
        })
}

/// A table cell with its content on the right side, so that the digits align.
fn cell(width: f32, content: Div) -> Div {
    div()
        .w(px(width))
        .flex_none()
        .flex()
        .justify_end()
        .child(content)
}

fn render_table_header() -> Div {
    let label = |width: f32, name: &'static str| cell(width, text(name, 12.0, GRAY));
    let corner_labels = |width: f32| CORNERS.map(|corner| label(width, corner.name));
    let group = |width: f32, name: &'static str| cell(width, heading(name, 12.0, LIGHT_GRAY));
    let corners = CORNERS.len() as f32;
    div()
        .child(
            div()
                .flex()
                .child(group(LAP_WIDTH + TIME_WIDTH, ""))
                .child(group(corners * DIPS_WIDTH, "Dips"))
                .child(group(corners * LOWEST_WIDTH, "Lowest (mm)"))
                .child(group(corners * TIRE_WIDTH, "Tire mean (°C)")),
        )
        .child(
            div()
                .flex()
                .child(label(LAP_WIDTH, "Lap"))
                .child(label(TIME_WIDTH, "Time"))
                .children(corner_labels(DIPS_WIDTH))
                .children(corner_labels(LOWEST_WIDTH))
                .children(corner_labels(TIRE_WIDTH))
                .child(label(BAR_WIDTH, "FARB"))
                .child(label(BAR_WIDTH, "RARB"))
                .child(label(WEIGHT_JACKER_WIDTH, "Weight jacker")),
        )
}

fn render_lap_row(
    loaded: &LoadedRecording,
    index: usize,
    cx: &mut Context<TelemetryPage>,
) -> AnyElement {
    let lap = &loaded.laps[index];
    let is_selected = loaded
        .selected
        .as_ref()
        .is_some_and(|selected| selected.index == index);
    let value = |width: f32, value: String| cell(width, num(value, 13.0, WHITE));
    let dips = by_corner(lap.ride_height.dips).map(|dips| {
        let color = if dips > 0 { DIP_COLOR } else { GRAY };
        cell(DIPS_WIDTH, num(dips.to_string(), 13.0, color))
    });
    let lowest = by_corner(lap.ride_height.lowest_mm).map(|height| {
        let color = if height <= DIP_HEIGHT_MM {
            DIP_COLOR
        } else {
            WHITE
        };
        cell(LOWEST_WIDTH, num(lowest_text(height), 13.0, color))
    });
    selectable_row(("telemetry-lap", index), is_selected)
        .child(value(LAP_WIDTH, lap.ride_height.lap.to_string()))
        .child(value(TIME_WIDTH, lap_time_text(lap.ride_height.lap_time_s)))
        .children(dips)
        .children(lowest)
        .children(lap.tires.clone().map(|tire| value(TIRE_WIDTH, tire)))
        .child(value(BAR_WIDTH, lap.front_bar.clone()))
        .child(value(BAR_WIDTH, lap.rear_bar.clone()))
        .child(value(WEIGHT_JACKER_WIDTH, lap.weight_jacker.clone()))
        .on_click(cx.listener(move |page, _, _, cx| {
            if let Content::Loaded(loaded) = &mut page.content {
                loaded.select_lap(index);
                cx.notify();
            }
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use checking_iracingio::ibt::Corners;
    use std::time::SystemTime;

    fn files(names: &[&str]) -> Vec<RecordingFile> {
        names
            .iter()
            .map(|name| RecordingFile {
                path: PathBuf::from(name),
                modified: SystemTime::UNIX_EPOCH,
            })
            .collect()
    }

    fn lap(left_front_dips: usize, right_rear_dips: usize, lowest_mm: f32) -> LapRideHeight {
        LapRideHeight {
            lap: 1,
            samples: 0..0,
            lap_time_s: 25.0,
            dips: Corners {
                left_front: left_front_dips,
                right_rear: right_rear_dips,
                ..Corners::default()
            },
            lowest_mm: Corners {
                left_front: 30.0,
                right_front: lowest_mm,
                left_rear: 30.0,
                right_rear: 30.0,
            },
        }
    }

    #[test]
    fn configured_folder_replaces_the_default() {
        let documents = Some(PathBuf::from("docs"));
        let configured = Some(PathBuf::from("mine"));
        assert_eq!(
            telemetry_folder(configured.clone(), documents.clone()),
            configured
        );
        assert_eq!(
            telemetry_folder(Some(PathBuf::new()), documents),
            Some(Path::new("docs").join("iRacing").join("telemetry"))
        );
        assert_eq!(telemetry_folder(None, None), None);
    }

    #[test]
    fn a_folder_that_cannot_be_used_gives_a_problem() {
        let missing = std::env::temp_dir().join("checking-no-such-telemetry-folder");
        assert_eq!(list_recordings(None), Err(FolderProblem::NoDefault));
        assert_eq!(
            list_recordings(Some(missing.clone())),
            Err(FolderProblem::Missing(missing))
        );
    }

    #[test]
    fn folder_messages_say_what_to_do() {
        let folder = PathBuf::from("telemetry");
        let config = Path::new("config.toml");
        for problem in [
            FolderProblem::Missing(folder.clone()),
            FolderProblem::Empty(folder),
        ] {
            let message = problem.message(config);
            assert!(message.contains("push Alt+L"), "{message}");
            assert!(message.contains("config.toml"), "{message}");
        }
    }

    #[test]
    fn a_new_recording_replaces_the_selected_file() {
        let before = files(&["b", "a"]);
        let after = files(&["c", "b", "a"]);
        let selected = Some(Path::new("a"));
        assert_eq!(file_to_read(&before, &after, selected), Some("c".into()));
        assert_eq!(file_to_read(&before, &before, selected), Some("a".into()));
    }

    #[test]
    fn the_newest_file_is_read_without_a_usable_selection() {
        let after = files(&["b", "a"]);
        assert_eq!(file_to_read(&[], &after, None), Some("b".into()));
        assert_eq!(
            file_to_read(&after, &after, Some(Path::new("deleted"))),
            Some("b".into())
        );
        assert_eq!(file_to_read(&after, &[], None), None);
    }

    #[test]
    fn range_text_shows_a_range_only_after_a_change() {
        assert_eq!(range_text([5.0, 5.0].into_iter()), "5");
        assert_eq!(range_text([0.0, 10.0, -20.0].into_iter()), "-20 to 10");
        assert_eq!(range_text([4.9, 5.1].into_iter()), "5");
        assert_eq!(range_text([].into_iter()), "-");
    }

    #[test]
    fn mean_text_ignores_values_that_are_not_finite() {
        assert_eq!(mean_text([80.0, f32::NAN, 91.0].into_iter()), "86");
        assert_eq!(mean_text([f32::NAN].into_iter()), "-");
    }

    #[test]
    fn lap_time_text_adds_minutes_from_60_seconds() {
        assert_eq!(lap_time_text(24.93), "24.93 s");
        assert_eq!(lap_time_text(59.999), "1:00.00");
        assert_eq!(lap_time_text(65.5), "1:05.50");
    }

    #[test]
    fn lowest_text_of_a_corner_without_heights_is_a_dash() {
        assert_eq!(lowest_text(-3.25), "-3.2");
        assert_eq!(lowest_text(0.04), "<0.1");
        assert_eq!(lowest_text(f32::NAN), "-");
    }

    #[test]
    fn only_the_newest_file_can_be_a_recording_in_progress() {
        let newest = unreadable_file_message("a", true, None);
        let older = unreadable_file_message("a", false, None);
        assert!(
            newest.contains("push Alt+L to stop the recording"),
            "{newest}"
        );
        assert!(older.contains("Select a different recording"), "{older}");
    }

    #[test]
    fn a_car_without_ride_heights_is_not_a_damaged_file() {
        let error = anyhow::Error::from(MissingRideHeight("LFrideHeight")).context("Cannot read a");
        for is_newest in [true, false] {
            let message = unreadable_file_message("a", is_newest, Some(&error));
            assert!(message.starts_with("a has no ride heights"), "{message}");
        }
    }

    #[test]
    fn dips_text_has_a_singular() {
        assert_eq!([0, 1, 2].map(dips_text), ["No dips", "1 dip", "2 dips"]);
    }

    #[test]
    fn worst_lap_has_the_most_dips_of_all_corners() {
        let laps = [lap(3, 0, -9.0), lap(2, 2, -1.0), lap(0, 0, 5.0)];
        assert_eq!(worst_lap(laps.iter()), Some(1));
        assert_eq!(worst_lap([].iter()), None);
    }

    #[test]
    fn worst_lap_without_dips_is_the_lowest_lap() {
        let laps = [lap(0, 0, 5.0), lap(0, 0, 2.0), lap(0, 0, 4.0)];
        assert_eq!(worst_lap(laps.iter()), Some(1));
    }

    #[test]
    fn a_lap_row_has_the_settings_of_its_samples() {
        let samples = [(5.0, -20.0), (6.0, 10.0)].map(|(front_bar, weight_jacker)| Sample {
            front_bar: Some(front_bar),
            rear_bar: None,
            weight_jacker: Some(weight_jacker),
            ..Sample::default()
        });
        let row = LapRow::new(lap(0, 0, 5.0), &samples);
        assert_eq!(
            [row.front_bar, row.rear_bar, row.weight_jacker],
            ["5 to 6", "-", "-20 to 10"]
        );
    }
}
