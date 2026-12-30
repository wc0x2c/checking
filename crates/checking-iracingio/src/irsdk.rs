//! Reads the layout of the iRacing shared memory (`irsdk_header` of the iRacing SDK).
//!
//! iRacing writes to the memory while this code reads it, and a different program can make memory
//! with the same name. Thus each offset and size from the memory is checked before use.

use anyhow::{Context, Result, anyhow, ensure};
use deku::ctx::Endian;
use deku::prelude::*;
use std::collections::HashMap;

const HEADER_BYTES: usize = 112;
const VARIABLE_HEADER_BYTES: usize = 144;
/// Bit 0 of the status is `irsdk_stConnected`.
const STATUS_CONNECTED: i32 = 1;
/// `irsdk_MAX_VARS` of the iRacing SDK.
const MAX_VARIABLES: u32 = 4096;
const MAX_ROW_BYTES: u32 = 1 << 20;
const MAX_SESSION_INFO_BYTES: u32 = 16 << 20;
/// The number of times to copy a row before [`IrSdkClient::read_new_row`] gives up. A copy fails
/// only if iRacing writes to the same buffer at the same time.
const ROW_READ_ATTEMPTS: usize = 3;

// `irsdk_VarType`
const TYPE_BOOL: i32 = 1;
const TYPE_INT: i32 = 2;
const TYPE_BITFIELD: i32 = 3;
const TYPE_FLOAT: i32 = 4;
const TYPE_DOUBLE: i32 = 5;

/// Memory that iRacing writes to.
pub trait SharedMemory {
    /// Copies the bytes at `offset`. Returns an error if they are not fully in the memory.
    fn read(&self, offset: usize, length: usize) -> Result<Vec<u8>>;
}

/// `irsdk_header`
///
/// The SDK uses signed integers. The offsets and sizes are unsigned here, so a negative value is a
/// large value that the range checks reject.
#[derive(Debug, Clone, DekuRead)]
#[deku(endian = "little")]
struct Header {
    _version: i32,
    status: i32,
    _tick_rate: i32,
    session_info_update: i32,
    session_info_bytes: u32,
    session_info_offset: u32,
    variable_count: u32,
    variables_offset: u32,
    row_buffer_count: u32,
    row_bytes: u32,
    _padding: [i32; 2],
    row_buffers: [RowBuffer; 4],
}

/// `irsdk_varBuf`
#[derive(Debug, Clone, Copy, DekuRead)]
#[deku(ctx = "endian: Endian", endian = "endian")]
struct RowBuffer {
    tick_count: i32,
    offset: u32,
    _padding: [i32; 2],
}

/// `irsdk_varHeader`
#[derive(Debug, DekuRead)]
#[deku(endian = "little")]
struct VariableHeader {
    type_code: i32,
    /// The position in the row.
    offset: u32,
    count: u32,
    _count_as_time: u8,
    _padding: [u8; 3],
    /// Has zero padding.
    name: [u8; 32],
    _description: [u8; 64],
    _unit: [u8; 32],
}

/// The position and the type of a variable in a row.
#[derive(Debug, Clone, Copy)]
struct Variable {
    type_code: i32,
    offset: usize,
    count: usize,
}

/// The values of the header that tell if the list of variables can be different.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LayoutKey {
    session_info_update: i32,
    variable_count: u32,
    variables_offset: u32,
    row_bytes: u32,
}

pub struct IrSdkClient<M> {
    memory: M,
    /// The list of variables. It is read again only when its key changes, because it has about 300
    /// entries and each row needs about 60 of them.
    layout: Option<(LayoutKey, HashMap<String, Variable>)>,
    last_tick: Option<i32>,
}

impl<M: SharedMemory> IrSdkClient<M> {
    pub fn new(memory: M) -> Self {
        Self {
            memory,
            layout: None,
            last_tick: None,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.header()
            .is_ok_and(|header| header.status & STATUS_CONNECTED != 0)
    }

    /// Returns a counter that iRacing increments when the session info changes.
    pub fn session_info_update(&self) -> Result<i32> {
        Ok(self.header()?.session_info_update)
    }

    /// Returns the session info, which is a YAML document.
    pub fn session_info(&self) -> Result<String> {
        let header = self.header()?;
        ensure!(
            header.session_info_bytes <= MAX_SESSION_INFO_BYTES,
            "The iRacing session info has {} bytes, and the limit is {MAX_SESSION_INFO_BYTES}",
            header.session_info_bytes
        );
        let text = self
            .memory
            .read(
                header.session_info_offset as usize,
                header.session_info_bytes as usize,
            )
            .context("Cannot read the iRacing session info")?;
        Ok(decode_text(&text))
    }

    /// Returns the newest row, or `None` if iRacing did not write a row since the last call.
    pub fn read_new_row(&mut self) -> Result<Option<Row<'_>>> {
        for _ in 0..ROW_READ_ATTEMPTS {
            let header = self.header()?;
            let (index, buffer) = newest_buffer(&header)?;
            if self.last_tick == Some(buffer.tick_count) {
                return Ok(None);
            }
            ensure!(
                header.row_bytes <= MAX_ROW_BYTES,
                "An iRacing telemetry row has {} bytes, and the limit is {MAX_ROW_BYTES}",
                header.row_bytes
            );
            let bytes = self
                .memory
                .read(buffer.offset as usize, header.row_bytes as usize)
                .context("Cannot read the iRacing telemetry")?;
            // iRacing changes the tick count when it writes to the buffer, so a different value
            // means that the copy can contain two rows.
            if self.header()?.row_buffers[index].tick_count != buffer.tick_count {
                continue;
            }
            self.update_layout(&header)?;
            self.last_tick = Some(buffer.tick_count);
            let Some((_, variables)) = &self.layout else {
                return Ok(None);
            };
            return Ok(Some(Row { variables, bytes }));
        }
        Ok(None)
    }

    fn header(&self) -> Result<Header> {
        let bytes = self
            .memory
            .read(0, HEADER_BYTES)
            .context("Cannot read the iRacing header")?;
        let (_, header) = Header::from_bytes((&bytes, 0))?;
        Ok(header)
    }

    fn update_layout(&mut self, header: &Header) -> Result<()> {
        let key = LayoutKey {
            session_info_update: header.session_info_update,
            variable_count: header.variable_count,
            variables_offset: header.variables_offset,
            row_bytes: header.row_bytes,
        };
        if self.layout.as_ref().is_some_and(|(k, _)| *k == key) {
            return Ok(());
        }
        ensure!(
            header.variable_count <= MAX_VARIABLES,
            "iRacing has {} telemetry variables, and the limit is {MAX_VARIABLES}",
            header.variable_count
        );
        let bytes = self
            .memory
            .read(
                header.variables_offset as usize,
                header.variable_count as usize * VARIABLE_HEADER_BYTES,
            )
            .context("Cannot read the list of iRacing variables")?;
        let variables = bytes
            .as_chunks::<VARIABLE_HEADER_BYTES>()
            .0
            .iter()
            .map(|chunk| {
                let (_, variable) = VariableHeader::from_bytes((chunk, 0))?;
                Ok((
                    decode_text(&variable.name),
                    Variable {
                        type_code: variable.type_code,
                        offset: variable.offset as usize,
                        count: variable.count as usize,
                    },
                ))
            })
            .collect::<Result<_>>()?;
        self.layout = Some((key, variables));
        Ok(())
    }
}

fn newest_buffer(header: &Header) -> Result<(usize, RowBuffer)> {
    header
        .row_buffers
        .iter()
        .copied()
        .enumerate()
        .take(header.row_buffer_count as usize)
        .max_by_key(|(_, buffer)| buffer.tick_count)
        .ok_or_else(|| anyhow!("iRacing has no telemetry buffers"))
}

/// Reads text up to the first zero byte. iRacing writes UTF-8 or Windows-1252.
fn decode_text(bytes: &[u8]) -> String {
    let text = bytes.split(|&byte| byte == 0).next().unwrap_or_default();
    match str::from_utf8(text) {
        Ok(text) => text.to_owned(),
        // YAML does not permit the control characters that the bytes 0x80 to 0x9F become.
        Err(_) => text
            .iter()
            .map(|&byte| match byte {
                0x80..=0x9F => char::REPLACEMENT_CHARACTER,
                _ => char::from(byte),
            })
            .collect(),
    }
}

/// The values of one telemetry tick. A method returns `None` if the car or the session does not
/// have the variable, or if the variable has a different type.
pub struct Row<'a> {
    variables: &'a HashMap<String, Variable>,
    bytes: Vec<u8>,
}

impl Row<'_> {
    pub fn f32(&self, name: &str) -> Option<f32> {
        self.f32_array(name)?.first().copied()
    }

    pub fn f64(&self, name: &str) -> Option<f64> {
        let variable = self.variable(name, &[TYPE_DOUBLE])?;
        let bytes = self.bytes.get(variable.offset..)?.first_chunk()?;
        Some(f64::from_le_bytes(*bytes))
    }

    /// Reads an integer, a bitfield or a bool. A bool is 0 or 1.
    pub fn i32(&self, name: &str) -> Option<i32> {
        self.i32_array(name)?.first().copied()
    }

    pub fn f32_array(&self, name: &str) -> Option<Vec<f32>> {
        let variable = self.variable(name, &[TYPE_FLOAT])?;
        let values = self.values::<4>(variable)?;
        Some(values.map(f32::from_le_bytes).collect())
    }

    /// Reads integers, bitfields or bools. A bool is 0 or 1.
    pub fn i32_array(&self, name: &str) -> Option<Vec<i32>> {
        let variable = self.variable(name, &[TYPE_INT, TYPE_BITFIELD, TYPE_BOOL])?;
        if variable.type_code == TYPE_BOOL {
            let values = self.values::<1>(variable)?;
            return Some(values.map(|[byte]| i32::from(byte != 0)).collect());
        }
        let values = self.values::<4>(variable)?;
        Some(values.map(i32::from_le_bytes).collect())
    }

    fn variable(&self, name: &str, type_codes: &[i32]) -> Option<Variable> {
        self.variables
            .get(name)
            .copied()
            .filter(|variable| type_codes.contains(&variable.type_code))
    }

    /// Returns `None` if the variable is not fully in the row.
    fn values<const N: usize>(
        &self,
        variable: Variable,
    ) -> Option<impl Iterator<Item = [u8; N]> + '_> {
        let length = variable.count.checked_mul(N)?;
        let end = variable.offset.checked_add(length)?;
        let bytes = self.bytes.get(variable.offset..end)?;
        Some(bytes.as_chunks().0.iter().copied())
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use std::cell::RefCell;

    /// A value to put in a [`FakeMemory`].
    pub enum Value {
        Bools(Vec<bool>),
        Ints(Vec<i32>),
        Bits(u32),
        Floats(Vec<f32>),
        Double(f64),
    }

    impl Value {
        fn type_code(&self) -> i32 {
            match self {
                Self::Bools(_) => TYPE_BOOL,
                Self::Ints(_) => TYPE_INT,
                Self::Bits(_) => TYPE_BITFIELD,
                Self::Floats(_) => TYPE_FLOAT,
                Self::Double(_) => TYPE_DOUBLE,
            }
        }

        fn count(&self) -> usize {
            match self {
                Self::Bools(values) => values.len(),
                Self::Ints(values) => values.len(),
                Self::Floats(values) => values.len(),
                Self::Bits(_) | Self::Double(_) => 1,
            }
        }

        fn bytes(&self) -> Vec<u8> {
            match self {
                Self::Bools(values) => values.iter().map(|&value| u8::from(value)).collect(),
                Self::Ints(values) => values.iter().flat_map(|v| v.to_le_bytes()).collect(),
                Self::Bits(value) => value.to_le_bytes().to_vec(),
                Self::Floats(values) => values.iter().flat_map(|v| v.to_le_bytes()).collect(),
                Self::Double(value) => value.to_le_bytes().to_vec(),
            }
        }
    }

    pub const VARIABLE_COUNT_AT: usize = 24;
    pub const ROW_BYTES_AT: usize = 36;

    /// Memory with one row. The row has a byte that is not zero after each variable, so that a read
    /// of too many bytes gives an incorrect value.
    pub struct FakeMemory {
        pub bytes: RefCell<Vec<u8>>,
    }

    impl FakeMemory {
        pub fn new(session_info: &[u8], values: &[(&str, Value)]) -> Self {
            let mut row = Vec::new();
            let mut variables = Vec::new();
            for (name, value) in values {
                for number in [value.type_code(), row.len() as i32, value.count() as i32] {
                    variables.extend(number.to_le_bytes());
                }
                variables.extend([0; 4]);
                let mut name = name.as_bytes().to_vec();
                name.resize(32, 0);
                variables.extend(name);
                variables.extend([0; 96]);
                row.extend(value.bytes());
                row.push(0xFF);
            }
            let session_info_at = HEADER_BYTES + variables.len();
            let row_at = session_info_at + session_info.len();
            let header = [
                2,
                STATUS_CONNECTED,
                60,
                1,
                session_info.len() as i32,
                session_info_at as i32,
                values.len() as i32,
                HEADER_BYTES as i32,
                1,
                row.len() as i32,
                0,
                0,
                1,
                row_at as i32,
            ];
            let mut bytes: Vec<u8> = header.iter().flat_map(|v: &i32| v.to_le_bytes()).collect();
            bytes.resize(HEADER_BYTES, 0);
            bytes.extend(variables);
            bytes.extend(session_info);
            bytes.extend(row);
            Self {
                bytes: RefCell::new(bytes),
            }
        }

        pub fn set_header(&self, at: usize, value: i32) {
            self.bytes.borrow_mut()[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }

    impl SharedMemory for &FakeMemory {
        fn read(&self, offset: usize, length: usize) -> Result<Vec<u8>> {
            let bytes = self.bytes.borrow();
            let end = offset.checked_add(length).context("out of range")?;
            Ok(bytes.get(offset..end).context("out of range")?.to_vec())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{FakeMemory, ROW_BYTES_AT, VARIABLE_COUNT_AT, Value};
    use super::*;
    use std::cell::Cell;

    const STATUS_AT: usize = 4;
    const ROW_BUFFER_COUNT_AT: usize = 32;
    const TICK_AT: usize = 48;
    const ROW_OFFSET_AT: usize = 52;

    #[test]
    fn a_row_gives_each_type() {
        let memory = FakeMemory::new(
            b"",
            &[
                ("OnPitRoad", Value::Bools(vec![false])),
                ("CarIdxOnPitRoad", Value::Bools(vec![false, true])),
                ("CarIdxLap", Value::Ints(vec![3, -1])),
                ("SessionFlags", Value::Bits(0x8000_0004)),
                ("CarIdxLapDistPct", Value::Floats(vec![0.25, -1.0])),
                ("SessionTime", Value::Double(12.5)),
            ],
        );
        let mut client = IrSdkClient::new(&memory);
        let row = client.read_new_row().unwrap().unwrap();
        assert_eq!(row.i32("OnPitRoad"), Some(0));
        assert_eq!(row.i32_array("CarIdxOnPitRoad"), Some(vec![0, 1]));
        assert_eq!(row.i32_array("CarIdxLap"), Some(vec![3, -1]));
        assert_eq!(row.i32("SessionFlags"), Some(0x8000_0004_u32 as i32));
        assert_eq!(row.f32_array("CarIdxLapDistPct"), Some(vec![0.25, -1.0]));
        assert_eq!(row.f64("SessionTime"), Some(12.5));
        // A missing variable, and a variable with a different type.
        assert_eq!(row.i32("Gear"), None);
        assert_eq!(row.f32("SessionTime"), None);
    }

    #[test]
    fn a_row_is_read_one_time() {
        let memory = FakeMemory::new(b"", &[("Gear", Value::Ints(vec![4]))]);
        let mut client = IrSdkClient::new(&memory);
        assert!(client.read_new_row().unwrap().is_some());
        assert!(client.read_new_row().unwrap().is_none());
        memory.set_header(TICK_AT, 2);
        assert!(client.read_new_row().unwrap().is_some());
    }

    /// Changes the tick count after each read of a row, as if iRacing wrote to the buffer.
    struct BusyMemory<'a> {
        memory: &'a FakeMemory,
        row_offset: usize,
        tick: Cell<i32>,
    }

    impl SharedMemory for BusyMemory<'_> {
        fn read(&self, offset: usize, length: usize) -> Result<Vec<u8>> {
            let bytes = self.memory.read(offset, length);
            if offset == self.row_offset {
                self.tick.set(self.tick.get() + 1);
                self.memory.set_header(TICK_AT, self.tick.get());
            }
            bytes
        }
    }

    #[test]
    fn a_row_that_changes_during_the_copy_is_not_used() {
        let memory = FakeMemory::new(b"", &[("Gear", Value::Ints(vec![4]))]);
        let row_offset = u32::from_le_bytes(
            *memory.bytes.borrow()[ROW_OFFSET_AT..]
                .first_chunk()
                .unwrap(),
        ) as usize;
        let mut client = IrSdkClient::new(BusyMemory {
            memory: &memory,
            row_offset,
            tick: Cell::new(1),
        });
        assert!(client.read_new_row().unwrap().is_none());
    }

    #[test]
    fn a_corrupt_header_gives_an_error() {
        for (at, value) in [
            (VARIABLE_COUNT_AT, i32::MAX),
            (VARIABLE_COUNT_AT, 100),
            (ROW_BYTES_AT, -1),
            (ROW_BYTES_AT, 4096),
            (ROW_BUFFER_COUNT_AT, 0),
            (ROW_OFFSET_AT, -1),
        ] {
            let memory = FakeMemory::new(b"", &[("Gear", Value::Ints(vec![4]))]);
            memory.set_header(at, value);
            let mut client = IrSdkClient::new(&memory);
            assert!(client.read_new_row().is_err(), "{at} {value}");
        }
    }

    #[test]
    fn a_variable_outside_the_row_has_no_value() {
        let memory = FakeMemory::new(b"", &[("CarIdxLap", Value::Ints(vec![1, 2]))]);
        memory.set_header(ROW_BYTES_AT, 7);
        let mut client = IrSdkClient::new(&memory);
        let row = client.read_new_row().unwrap().unwrap();
        assert_eq!(row.i32_array("CarIdxLap"), None);
    }

    #[test]
    fn the_connected_bit_gives_the_connection() {
        let memory = FakeMemory::new(b"", &[]);
        let client = IrSdkClient::new(&memory);
        for (status, connected) in [(0, false), (1, true), (2, false), (3, true)] {
            memory.set_header(STATUS_AT, status);
            assert_eq!(client.is_connected(), connected, "{status}");
        }
    }

    #[test]
    fn session_info_ends_at_the_first_zero_and_can_be_windows_1252() {
        for (bytes, expected) in [
            (&b"new\0 old text"[..], "new"),
            ("Jos\u{e9}".as_bytes(), "Jos\u{e9}"),
            (b"Jos\xE9 \x80", "Jos\u{e9} \u{FFFD}"),
        ] {
            let memory = FakeMemory::new(bytes, &[]);
            assert_eq!(IrSdkClient::new(&memory).session_info().unwrap(), expected);
        }
    }
}
