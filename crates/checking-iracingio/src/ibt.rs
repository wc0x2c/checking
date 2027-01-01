//! Reads the `.ibt` telemetry files that iRacing records.

use crate::session_info::decode_text;
use anyhow::{Context, Result, ensure};
use core::fmt;
use core::marker::PhantomData;
use deku::ctx::Endian;
use deku::prelude::*;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const VERSION: u32 = 2;
/// `irsdk_MAX_VARS` of the iRacing SDK.
const MAX_VARIABLES: u32 = 4096;
/// A row of the Dallara IR18 has 1157 bytes.
const MAX_ROW_BYTES: u32 = 1 << 20;
/// More than 24 hours at 60 rows per second.
const MAX_ROWS: u64 = 6_000_000;
const MAX_SESSION_INFO_BYTES: u32 = 16 << 20;
/// A large buffer decreases the number of requests when the file is on a network share.
const READ_BUFFER_BYTES: usize = 1 << 20;

/// One value for each corner of the car.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Corners<T> {
    pub left_front: T,
    pub right_front: T,
    pub left_rear: T,
    pub right_rear: T,
}

/// The surface temperature across the tread of one tire, in °C.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TireTemperature {
    /// The edge that is nearest to the center of the car.
    pub inner: f32,
    pub middle: f32,
    pub outer: f32,
}

impl TireTemperature {
    pub fn mean(&self) -> f32 {
        (self.inner + self.middle + self.outer) / 3.0
    }
}

/// The values of one telemetry tick.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sample {
    pub session_time_s: f64,
    pub lap: i32,
    /// The position on the lap, from 0.0 to 1.0.
    pub lap_fraction: f32,
    pub speed_mps: f32,
    pub is_on_track: bool,
    pub is_on_pit_road: bool,
    pub ride_height_mm: Corners<f32>,
    /// `None` if the driver cannot adjust the front bar of this car.
    pub front_bar: Option<f32>,
    /// `None` if the driver cannot adjust the rear bar of this car.
    pub rear_bar: Option<f32>,
    /// `None` if this car has no weight jacker.
    pub weight_jacker: Option<f32>,
    /// `None` if the file does not have all the temperatures.
    pub tire_temperature_c: Option<Corners<TireTemperature>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    /// "Unknown track" if the session info is not readable.
    pub track_name: String,
    /// False if the session info is not readable.
    pub is_fixed_setup: bool,
    pub samples: Vec<Sample>,
}

impl Recording {
    /// Reads a file. The file can be one that iRacing still writes to, so an incomplete last row is
    /// ignored. The cause of the error is [`MissingRideHeight`] if the file has no ride heights.
    pub fn read(path: &Path) -> Result<Self> {
        let file = File::open(path)
            .with_context(|| format!("Cannot open the telemetry file {}", path.display()))?;
        let file_bytes = file
            .metadata()
            .with_context(|| format!("Cannot get the size of {}", path.display()))?
            .len();
        let mut reader = BufReader::with_capacity(READ_BUFFER_BYTES, file);
        Self::parse(&mut reader, file_bytes)
            .with_context(|| format!("Cannot read the telemetry file {}", path.display()))
    }

    fn parse<R: BufRead + Seek>(reader: &mut R, file_bytes: u64) -> Result<Self> {
        let (_, header) = Header::from_reader((reader, 0))
            .context("The file is too short to be an iRacing telemetry file")?;
        ensure!(
            header.version == VERSION,
            "The file is not an iRacing telemetry file of version {VERSION}. Its version is {}.",
            header.version
        );
        ensure!(
            header.variable_count <= MAX_VARIABLES,
            "The file is corrupt: it has {} variables, and the limit is {MAX_VARIABLES}",
            header.variable_count
        );
        ensure!(
            header.row_bytes <= MAX_ROW_BYTES,
            "The file is corrupt: a row has {} bytes, and the limit is {MAX_ROW_BYTES}",
            header.row_bytes
        );
        let header_bytes = reader.stream_position()?;
        let rows_offset = u64::from(header.row_buffers[0].offset);
        ensure!(
            (header_bytes..=file_bytes).contains(&rows_offset),
            "The file is corrupt: the rows start at byte {rows_offset} of {file_bytes}"
        );

        let row_layout = RowLayout::read(reader, &header)?;
        let session_info = SessionInfo::read(reader, &header)?;

        // The record count in the disk header is not correct while iRacing writes the file.
        let row_count = (file_bytes - rows_offset) / u64::from(header.row_bytes);
        ensure!(
            row_count <= MAX_ROWS,
            "The file has {row_count} rows, and the limit is {MAX_ROWS}"
        );
        reader.seek(SeekFrom::Start(rows_offset))?;
        let mut row = vec![0; header.row_bytes as usize];
        let mut samples = Vec::with_capacity(row_count as usize);
        for row_index in 0..row_count {
            let sample = reader
                .read_exact(&mut row)
                .map_err(anyhow::Error::from)
                .and_then(|()| row_layout.sample(&row))
                .with_context(|| format!("Cannot read row {row_index} of {row_count}"))?;
            samples.push(sample);
        }

        Ok(Self {
            track_name: session_info
                .weekend_value("TrackDisplayName")
                .unwrap_or("Unknown track")
                .to_owned(),
            is_fixed_setup: session_info.weekend_value("IsFixedSetup") == Some("1"),
            samples,
        })
    }
}

/// The file has no variable with this name, because the car does not record its ride heights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingRideHeight(pub &'static str);

impl fmt::Display for MissingRideHeight {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "The file has no ride heights: the variable {} is missing. \
             Use a recording of a car that has them.",
            self.0
        )
    }
}

impl core::error::Error for MissingRideHeight {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingFile {
    pub path: PathBuf,
    pub modified: SystemTime,
}

impl RecordingFile {
    /// Lists the `.ibt` files in a folder, with the newest file first. Does not
    /// look in the folders below it.
    pub fn list(folder: &Path) -> Result<Vec<Self>> {
        let cannot_list = || format!("Cannot list the telemetry folder {}", folder.display());
        let mut files = Vec::new();
        for entry in fs::read_dir(folder).with_context(cannot_list)? {
            let path = entry.with_context(cannot_list)?.path();
            let is_ibt = path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("ibt"));
            if !is_ibt {
                continue;
            }
            // One file that was deleted after `read_dir` must not hide the other files.
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            if metadata.is_file() {
                let modified = metadata.modified().with_context(cannot_list)?;
                files.push(Self { path, modified });
            }
        }
        files.sort_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.path.cmp(&b.path))
        });
        Ok(files)
    }
}

/// `irsdk_header`, and the `irsdk_diskSubHeader` that follows it in a file.
///
/// The SDK uses signed integers. The offsets and sizes are unsigned here, so a negative value is a
/// large value that the range checks reject.
#[derive(Debug, DekuRead)]
#[deku(endian = "little")]
struct Header {
    version: u32,
    _status: i32,
    _tick_rate: i32,
    _session_info_update: i32,
    session_info_bytes: u32,
    session_info_offset: u32,
    variable_count: u32,
    variables_offset: u32,
    _row_buffer_count: i32,
    row_bytes: u32,
    _padding: [i32; 2],
    /// A file uses only the first one.
    row_buffers: [RowBuffer; 4],
    _disk_header: DiskHeader,
}

/// `irsdk_varBuf`
#[derive(Debug, DekuRead)]
#[deku(ctx = "endian: Endian", endian = "endian")]
struct RowBuffer {
    _tick_count: i32,
    offset: u32,
    _padding: [i32; 2],
}

/// `irsdk_diskSubHeader`
#[derive(Debug, DekuRead)]
#[deku(ctx = "endian: Endian", endian = "endian")]
struct DiskHeader {
    _start_date: i64,
    _start_time_s: f64,
    _end_time_s: f64,
    _lap_count: i32,
    _record_count: i32,
}

/// `irsdk_varHeader`
#[derive(Debug, DekuRead)]
#[deku(endian = "little")]
struct VariableHeader {
    type_code: i32,
    /// The position in the row.
    offset: u32,
    _count: i32,
    _count_as_time: u8,
    _padding: [u8; 3],
    /// Has zero padding.
    name: [u8; 32],
    _description: [u8; 64],
    _unit: [u8; 32],
}

/// The positions in a row of the variables that a `Sample` contains.
struct RowLayout {
    session_time: Variable<f64>,
    lap: Variable<i32>,
    lap_fraction: Variable<f32>,
    speed: Variable<f32>,
    is_on_track: Variable<bool>,
    is_on_pit_road: Variable<bool>,
    ride_height_m: Corners<Variable<f32>>,
    front_bar: Option<Variable<f32>>,
    rear_bar: Option<Variable<f32>>,
    weight_jacker: Option<Variable<f32>>,
    tire_temperature: Option<Corners<TireVariables>>,
}

impl RowLayout {
    fn read<R: Read + Seek>(reader: &mut R, header: &Header) -> Result<Self> {
        reader.seek(SeekFrom::Start(header.variables_offset.into()))?;
        let variables = (0..header.variable_count)
            .map(|_| VariableHeader::from_reader((reader, 0)).map(|(_, variable)| variable))
            .collect::<Result<Vec<_>, _>>()
            .context("Cannot read the list of variables")?;

        let row_bytes = header.row_bytes as usize;
        let ride_height = |name| {
            Variable::find(&variables, name, row_bytes)?
                .ok_or_else(|| anyhow::Error::from(MissingRideHeight(name)))
        };
        Ok(Self {
            session_time: Variable::require(&variables, "SessionTime", row_bytes)?,
            lap: Variable::require(&variables, "Lap", row_bytes)?,
            lap_fraction: Variable::require(&variables, "LapDistPct", row_bytes)?,
            speed: Variable::require(&variables, "Speed", row_bytes)?,
            is_on_track: Variable::require(&variables, "IsOnTrack", row_bytes)?,
            is_on_pit_road: Variable::require(&variables, "OnPitRoad", row_bytes)?,
            ride_height_m: Corners {
                left_front: ride_height("LFrideHeight")?,
                right_front: ride_height("RFrideHeight")?,
                left_rear: ride_height("LRrideHeight")?,
                right_rear: ride_height("RRrideHeight")?,
            },
            front_bar: Variable::find(&variables, "dcAntiRollFront", row_bytes)?,
            rear_bar: Variable::find(&variables, "dcAntiRollRear", row_bytes)?,
            weight_jacker: Variable::find(&variables, "dcWeightJackerRight", row_bytes)?,
            tire_temperature: TireVariables::find_all(&variables, row_bytes)?,
        })
    }

    fn sample(&self, row: &[u8]) -> Result<Sample> {
        // A height that is not a number is NaN, so that an infinite height is not a dip.
        let millimeters = |height_m: &Variable<f32>| {
            height_m
                .read(row)
                .map(|m| if m.is_finite() { m * 1000.0 } else { f32::NAN })
        };
        let adjustment = |variable: &Option<Variable<f32>>| {
            variable
                .as_ref()
                .map(|variable| variable.read(row))
                .transpose()
        };
        Ok(Sample {
            session_time_s: self.session_time.read(row)?,
            lap: self.lap.read(row)?,
            lap_fraction: self.lap_fraction.read(row)?,
            speed_mps: self.speed.read(row)?,
            is_on_track: self.is_on_track.read(row)?,
            is_on_pit_road: self.is_on_pit_road.read(row)?,
            ride_height_mm: Corners {
                left_front: millimeters(&self.ride_height_m.left_front)?,
                right_front: millimeters(&self.ride_height_m.right_front)?,
                left_rear: millimeters(&self.ride_height_m.left_rear)?,
                right_rear: millimeters(&self.ride_height_m.right_rear)?,
            },
            front_bar: adjustment(&self.front_bar)?,
            rear_bar: adjustment(&self.rear_bar)?,
            weight_jacker: adjustment(&self.weight_jacker)?,
            tire_temperature_c: self
                .tire_temperature
                .as_ref()
                .map(|tires| {
                    anyhow::Ok(Corners {
                        left_front: tires.left_front.read(row)?,
                        right_front: tires.right_front.read(row)?,
                        left_rear: tires.left_rear.read(row)?,
                        right_rear: tires.right_rear.read(row)?,
                    })
                })
                .transpose()?,
        })
    }
}

/// The variables of [`TireTemperature`].
struct TireVariables {
    inner: Variable<f32>,
    middle: Variable<f32>,
    outer: Variable<f32>,
}

impl TireVariables {
    /// Returns `None` if the file does not have all the temperatures.
    ///
    /// iRacing names the edges of a tire left and right, as the driver sees them. It also records the
    /// carcass temperature, but that changes only in the pits.
    fn find_all(variables: &[VariableHeader], row_bytes: usize) -> Result<Option<Corners<Self>>> {
        let left_front = Self::find(variables, ["LFtempR", "LFtempM", "LFtempL"], row_bytes)?;
        let right_front = Self::find(variables, ["RFtempL", "RFtempM", "RFtempR"], row_bytes)?;
        let left_rear = Self::find(variables, ["LRtempR", "LRtempM", "LRtempL"], row_bytes)?;
        let right_rear = Self::find(variables, ["RRtempL", "RRtempM", "RRtempR"], row_bytes)?;
        Ok(match (left_front, right_front, left_rear, right_rear) {
            (Some(left_front), Some(right_front), Some(left_rear), Some(right_rear)) => {
                Some(Corners {
                    left_front,
                    right_front,
                    left_rear,
                    right_rear,
                })
            }
            _ => None,
        })
    }

    /// Finds the inner, middle and outer variables. Returns `None` if one is missing.
    fn find(
        variables: &[VariableHeader],
        names: [&str; 3],
        row_bytes: usize,
    ) -> Result<Option<Self>> {
        let [inner, middle, outer] = names.map(|name| Variable::find(variables, name, row_bytes));
        Ok(match (inner?, middle?, outer?) {
            (Some(inner), Some(middle), Some(outer)) => Some(Self {
                inner,
                middle,
                outer,
            }),
            _ => None,
        })
    }

    fn read(&self, row: &[u8]) -> Result<TireTemperature> {
        Ok(TireTemperature {
            inner: self.inner.read(row)?,
            middle: self.middle.read(row)?,
            outer: self.outer.read(row)?,
        })
    }
}

/// The position in a row of a variable with the type `T`. The variable is always fully in the row.
struct Variable<T> {
    offset: usize,
    value_type: PhantomData<T>,
}

impl<T: RowValue> Variable<T> {
    /// Returns `None` if the file does not have the variable.
    fn find(variables: &[VariableHeader], name: &str, row_bytes: usize) -> Result<Option<Self>> {
        let Some(variable) = variables.iter().find(|variable| {
            variable
                .name
                .split(|&byte| byte == 0)
                .next()
                .is_some_and(|variable_name| variable_name == name.as_bytes())
        }) else {
            return Ok(None);
        };
        ensure!(
            variable.type_code == T::TYPE_CODE,
            "The variable {name} has the type {}, and it must have the type {}",
            variable.type_code,
            T::TYPE_CODE
        );
        let offset = variable.offset as usize;
        ensure!(
            offset
                .checked_add(size_of::<T>())
                .is_some_and(|end| end <= row_bytes),
            "The file is corrupt: the variable {name} is at byte {offset} of a row of {row_bytes} bytes"
        );
        Ok(Some(Self {
            offset,
            value_type: PhantomData,
        }))
    }

    fn require(variables: &[VariableHeader], name: &str, row_bytes: usize) -> Result<Self> {
        Self::find(variables, name, row_bytes)?
            .with_context(|| format!("The file has no variable {name}"))
    }

    fn read(&self, row: &[u8]) -> Result<T> {
        let mut reader = Reader::new(Cursor::new(&row[self.offset..]));
        Ok(T::from_reader_with_ctx(&mut reader, Endian::Little)?)
    }
}

trait RowValue: for<'a> DekuReader<'a, Endian> {
    /// The `irsdk_VarType` of this type.
    const TYPE_CODE: i32;
}

impl RowValue for bool {
    const TYPE_CODE: i32 = 1;
}

impl RowValue for i32 {
    const TYPE_CODE: i32 = 2;
}

impl RowValue for f32 {
    const TYPE_CODE: i32 = 4;
}

impl RowValue for f64 {
    const TYPE_CODE: i32 = 5;
}

/// The session info text. It looks like YAML, but iRacing does not quote its values correctly. For
/// example, `TrackDisplayName: [Legacy] Phoenix Raceway` is not valid YAML.
struct SessionInfo(String);

impl SessionInfo {
    fn read<R: Read + Seek>(reader: &mut R, header: &Header) -> Result<Self> {
        reader.seek(SeekFrom::Start(header.session_info_offset.into()))?;
        let mut text = Vec::new();
        reader
            .take(header.session_info_bytes.min(MAX_SESSION_INFO_BYTES).into())
            .read_to_end(&mut text)
            .context("Cannot read the session info")?;
        Ok(Self(decode_text(&text)))
    }

    /// Returns the value of a key in the section `WeekendInfo`, or `None` if it is missing or empty.
    fn weekend_value(&self, key: &str) -> Option<&str> {
        self.0
            .lines()
            .skip_while(|line| line.trim_end() != "WeekendInfo:")
            .skip(1)
            .take_while(|line| line.is_empty() || line.starts_with(' '))
            .find_map(|line| line.trim().strip_prefix(key)?.strip_prefix(':'))
            .map(|value| value.trim().trim_matches('"'))
            .filter(|value| !value.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tempfile::tempdir;

    const VARIABLES_AT: usize = 144;
    const VARIABLE_BYTES: usize = 144;
    const ROW_BYTES_AT: usize = 36;
    const ROWS_OFFSET_AT: usize = 52;
    const SESSION_INFO: &str = "---\nWeekendInfo:\n TrackDisplayName: \"Kansas Speedway\"\n \
        WeekendOptions:\n  IsFixedSetup: 1\n\nDriverInfo:\n UserName: \"bad\" name: [\n";

    /// The first variable is one that `Recording` does not use.
    const VARIABLES: [(&str, i32); 26] = [
        ("SessionTick", 2),
        ("SessionTime", 5),
        ("Lap", 2),
        ("LapDistPct", 4),
        ("Speed", 4),
        ("IsOnTrack", 1),
        ("OnPitRoad", 1),
        ("LFrideHeight", 4),
        ("RFrideHeight", 4),
        ("LRrideHeight", 4),
        ("RRrideHeight", 4),
        ("dcAntiRollFront", 4),
        ("dcAntiRollRear", 4),
        ("dcWeightJackerRight", 4),
        ("LFtempL", 4),
        ("LFtempM", 4),
        ("LFtempR", 4),
        ("RFtempL", 4),
        ("RFtempM", 4),
        ("RFtempR", 4),
        ("LRtempL", 4),
        ("LRtempM", 4),
        ("LRtempR", 4),
        ("RRtempL", 4),
        ("RRtempM", 4),
        ("RRtempR", 4),
    ];
    const ROW_BYTES: usize = 102;

    fn tire(inner: f32, middle: f32, outer: f32) -> TireTemperature {
        TireTemperature {
            inner,
            middle,
            outer,
        }
    }

    fn samples() -> Vec<Sample> {
        let first = Sample {
            session_time_s: 12.5,
            lap: 3,
            lap_fraction: 0.25,
            speed_mps: 90.0,
            is_on_track: true,
            is_on_pit_road: false,
            ride_height_mm: Corners {
                left_front: 500.0,
                right_front: -250.0,
                left_rear: 125.0,
                right_rear: 0.0,
            },
            front_bar: Some(2.0),
            rear_bar: Some(5.0),
            weight_jacker: Some(-3.0),
            tire_temperature_c: Some(Corners {
                left_front: tire(73.0, 72.0, 71.0),
                right_front: tire(81.0, 82.0, 83.0),
                left_rear: tire(93.0, 92.0, 91.0),
                right_rear: tire(101.0, 102.0, 103.0),
            }),
        };
        let second = Sample {
            lap: 4,
            is_on_track: false,
            is_on_pit_road: true,
            ..first
        };
        vec![first, second]
    }

    fn encode(sample: &Sample, variable: &str) -> Vec<u8> {
        let height = &sample.ride_height_mm;
        let tires = sample.tire_temperature_c.unwrap_or_default();
        match variable {
            "LFtempL" => tires.left_front.outer.to_le_bytes().to_vec(),
            "LFtempM" => tires.left_front.middle.to_le_bytes().to_vec(),
            "LFtempR" => tires.left_front.inner.to_le_bytes().to_vec(),
            "RFtempL" => tires.right_front.inner.to_le_bytes().to_vec(),
            "RFtempM" => tires.right_front.middle.to_le_bytes().to_vec(),
            "RFtempR" => tires.right_front.outer.to_le_bytes().to_vec(),
            "LRtempL" => tires.left_rear.outer.to_le_bytes().to_vec(),
            "LRtempM" => tires.left_rear.middle.to_le_bytes().to_vec(),
            "LRtempR" => tires.left_rear.inner.to_le_bytes().to_vec(),
            "RRtempL" => tires.right_rear.inner.to_le_bytes().to_vec(),
            "RRtempM" => tires.right_rear.middle.to_le_bytes().to_vec(),
            "RRtempR" => tires.right_rear.outer.to_le_bytes().to_vec(),
            "SessionTime" => sample.session_time_s.to_le_bytes().to_vec(),
            "Lap" => sample.lap.to_le_bytes().to_vec(),
            "LapDistPct" => sample.lap_fraction.to_le_bytes().to_vec(),
            "Speed" => sample.speed_mps.to_le_bytes().to_vec(),
            "IsOnTrack" => vec![sample.is_on_track.into()],
            "OnPitRoad" => vec![sample.is_on_pit_road.into()],
            "LFrideHeight" => (height.left_front / 1000.0).to_le_bytes().to_vec(),
            "RFrideHeight" => (height.right_front / 1000.0).to_le_bytes().to_vec(),
            "LRrideHeight" => (height.left_rear / 1000.0).to_le_bytes().to_vec(),
            "RRrideHeight" => (height.right_rear / 1000.0).to_le_bytes().to_vec(),
            "dcAntiRollFront" => sample.front_bar.unwrap_or_default().to_le_bytes().to_vec(),
            "dcAntiRollRear" => sample.rear_bar.unwrap_or_default().to_le_bytes().to_vec(),
            "dcWeightJackerRight" => sample
                .weight_jacker
                .unwrap_or_default()
                .to_le_bytes()
                .to_vec(),
            _ => vec![0xFF; 4],
        }
    }

    fn put(file: &mut [u8], at: usize, value: i32) {
        file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn file_without(missing: &[&str], session_info: &[u8]) -> Vec<u8> {
        let variables = VARIABLES
            .iter()
            .filter(|(name, _)| !missing.contains(name))
            .collect::<Vec<_>>();
        let session_info_offset = VARIABLES_AT + variables.len() * VARIABLE_BYTES;
        let rows_offset = session_info_offset + session_info.len() + 1;

        let mut file = vec![0; rows_offset];
        let mut row_bytes = 0;
        for (index, (name, type_code)) in variables.iter().enumerate() {
            let at = VARIABLES_AT + index * VARIABLE_BYTES;
            put(&mut file, at, *type_code);
            put(&mut file, at + 4, row_bytes);
            file[at + 16..at + 16 + name.len()].copy_from_slice(name.as_bytes());
            row_bytes += encode(&Sample::default(), name).len() as i32;
        }
        put(&mut file, 0, 2);
        put(&mut file, 16, session_info.len() as i32 + 1);
        put(&mut file, 20, session_info_offset as i32);
        put(&mut file, 24, variables.len() as i32);
        put(&mut file, 28, VARIABLES_AT as i32);
        put(&mut file, 32, 1);
        put(&mut file, ROW_BYTES_AT, row_bytes);
        put(&mut file, ROWS_OFFSET_AT, rows_offset as i32);
        file[session_info_offset..rows_offset - 1].copy_from_slice(session_info);
        for sample in samples() {
            file.extend(variables.iter().flat_map(|(name, _)| encode(&sample, name)));
        }
        file
    }

    fn read(file: &[u8]) -> Result<Recording> {
        let folder = tempdir()?;
        let path = folder.path().join("test.ibt");
        fs::write(&path, file)?;
        Recording::read(&path)
    }

    /// Returns the text of the error below the one that contains the path.
    fn read_error(file: &[u8]) -> String {
        let error = read(file).expect_err("the file is bad");
        error
            .chain()
            .nth(1)
            .expect("the error has a cause")
            .to_string()
    }

    #[test]
    fn reads_all_values_and_ignores_a_partial_last_row() {
        let mut file = file_without(&[], SESSION_INFO.as_bytes());
        file.extend([0; 10]);
        assert_eq!(
            read(&file).unwrap(),
            Recording {
                track_name: "Kansas Speedway".to_owned(),
                is_fixed_setup: true,
                samples: samples(),
            }
        );
    }

    #[test]
    fn missing_optional_values_are_none() {
        let missing = [
            "dcAntiRollFront",
            "dcAntiRollRear",
            "dcWeightJackerRight",
            "RRtempM",
        ];
        let expected = samples()
            .into_iter()
            .map(|sample| Sample {
                front_bar: None,
                rear_bar: None,
                weight_jacker: None,
                tire_temperature_c: None,
                ..sample
            })
            .collect::<Vec<_>>();
        let recording = read(&file_without(&missing, SESSION_INFO.as_bytes())).unwrap();
        assert_eq!(recording.samples, expected);
    }

    #[test]
    fn session_info_can_be_bad_or_in_windows_1252() {
        let cases: [(&[u8], &str); 6] = [
            (b"", "Unknown track"),
            (b"WeekendInfo:\n TrackDisplayName:\n", "Unknown track"),
            (
                b"DriverInfo:\n TrackDisplayName: Bad\nWeekendInfo:\nX:\n TrackDisplayName: Bad\n",
                "Unknown track",
            ),
            (
                b"WeekendInfo:\n TrackDisplayName: [Legacy] Phoenix Raceway - 2008\n",
                "[Legacy] Phoenix Raceway - 2008",
            ),
            (
                b"WeekendInfo:\n TrackDisplayName: Aut\xF3dromo \x92\n",
                "Aut\u{F3}dromo \u{2019}",
            ),
            (
                "WeekendInfo:\n TrackDisplayName: Aut\u{F3}dromo\n".as_bytes(),
                "Aut\u{F3}dromo",
            ),
        ];
        for (session_info, track_name) in cases {
            assert_eq!(
                read(&file_without(&[], session_info)).unwrap(),
                Recording {
                    track_name: track_name.to_owned(),
                    is_fixed_setup: false,
                    samples: samples(),
                }
            );
        }
    }

    #[test]
    fn missing_variables_are_an_error() {
        let error = read(&file_without(&["LRrideHeight"], b"")).unwrap_err();
        assert_eq!(
            error.downcast_ref::<MissingRideHeight>(),
            Some(&MissingRideHeight("LRrideHeight"))
        );
        assert_eq!(
            read_error(&file_without(&["Speed"], b"")),
            "The file has no variable Speed"
        );
    }

    #[test]
    fn bad_header_values_are_an_error() {
        let good = file_without(&[], b"");
        let rows_at = good.len() - 2 * ROW_BYTES;
        let cases = [
            (
                0,
                1,
                "The file is not an iRacing telemetry file of version 2. Its version is 1."
                    .to_owned(),
            ),
            (
                24,
                -1,
                "The file is corrupt: it has 4294967295 variables, and the limit is 4096"
                    .to_owned(),
            ),
            (28, -1, "Cannot read the list of variables".to_owned()),
            (
                ROW_BYTES_AT,
                -1,
                "The file is corrupt: a row has 4294967295 bytes, and the limit is 1048576"
                    .to_owned(),
            ),
            (
                ROW_BYTES_AT,
                0,
                "The file is corrupt: the variable SessionTime is at byte 4 of a row of 0 bytes"
                    .to_owned(),
            ),
            (
                ROWS_OFFSET_AT,
                0,
                format!(
                    "The file is corrupt: the rows start at byte 0 of {}",
                    good.len()
                ),
            ),
            (
                ROWS_OFFSET_AT,
                -1,
                format!(
                    "The file is corrupt: the rows start at byte 4294967295 of {}",
                    good.len()
                ),
            ),
            (
                VARIABLES_AT + VARIABLE_BYTES,
                4,
                "The variable SessionTime has the type 4, and it must have the type 5".to_owned(),
            ),
            (
                VARIABLES_AT + VARIABLE_BYTES + 4,
                -1,
                "The file is corrupt: the variable SessionTime is at byte 4294967295 of a row of \
                 102 bytes"
                    .to_owned(),
            ),
            // The byte 24 of a row is `IsOnTrack`.
            (rows_at + 24, 2, "Cannot read row 0 of 2".to_owned()),
        ];
        for (at, value, message) in cases {
            let mut file = good.clone();
            put(&mut file, at, value);
            assert_eq!(read_error(&file), message);
        }
    }

    #[test]
    fn an_infinite_height_is_not_a_number() {
        let mut file = file_without(&[], b"");
        // The byte 26 of a row is `LFrideHeight`.
        let height_at = file.len() - 2 * ROW_BYTES + 26;
        file[height_at..height_at + 4].copy_from_slice(&f32::NEG_INFINITY.to_le_bytes());
        let height = read(&file).unwrap().samples[0].ride_height_mm;
        assert!(height.left_front.is_nan());
        assert_eq!(height.right_front, -250.0);
    }

    #[test]
    fn a_truncated_or_damaged_file_does_not_panic() {
        let good = file_without(&[], SESSION_INFO.as_bytes());
        for length in (0..good.len()).step_by(5) {
            let _ = Recording::parse(&mut Cursor::new(&good[..length]), length as u64);
        }
        // The header and the first two variables.
        for at in 0..VARIABLES_AT + 2 * VARIABLE_BYTES {
            for value in [0x00, 0x7F, 0x80, 0xFF] {
                let mut file = good.clone();
                file[at] = value;
                let _ = Recording::parse(&mut Cursor::new(&file), file.len() as u64);
            }
        }
    }

    #[test]
    fn too_many_rows_are_an_error() {
        let mut header = file_without(&[], b"");
        put(&mut header, ROWS_OFFSET_AT, 144);
        let error = Recording::parse(
            &mut Cursor::new(header),
            144 + ROW_BYTES as u64 * (MAX_ROWS + 1),
        )
        .expect_err("the limit is less than the number of rows");
        assert_eq!(
            error.to_string(),
            "The file has 6000001 rows, and the limit is 6000000"
        );
    }

    #[test]
    fn a_short_file_is_an_error() {
        for file in [&[][..], &file_without(&[], b"")[..143]] {
            assert_eq!(
                read_error(file),
                "The file is too short to be an iRacing telemetry file"
            );
        }
    }

    #[test]
    fn lists_only_the_ibt_files_with_the_newest_first() {
        let folder = tempdir().unwrap();
        let modified = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        for (name, seconds) in [("old.ibt", 1), ("new.IBT", 3), ("mid.ibt", 2), ("x.txt", 4)] {
            let file = File::create(folder.path().join(name)).unwrap();
            file.set_modified(modified(seconds)).unwrap();
        }
        let sub_folder = folder.path().join("folder.ibt");
        fs::create_dir(&sub_folder).unwrap();
        File::create(sub_folder.join("inner.ibt")).unwrap();

        let expected =
            [("new.IBT", 3), ("mid.ibt", 2), ("old.ibt", 1)].map(|(name, seconds)| RecordingFile {
                path: folder.path().join(name),
                modified: modified(seconds),
            });
        assert_eq!(RecordingFile::list(folder.path()).unwrap(), expected);
    }

    #[test]
    fn a_folder_that_does_not_exist_is_an_error() {
        let folder = tempdir().unwrap().path().join("missing");
        assert_eq!(
            RecordingFile::list(&folder).unwrap_err().to_string(),
            format!("Cannot list the telemetry folder {}", folder.display())
        );
    }
}
