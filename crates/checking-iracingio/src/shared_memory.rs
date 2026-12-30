//! Opens the shared memory of iRacing on Windows.

use crate::irsdk::SharedMemory;
use anyhow::{Context, Result, anyhow, ensure};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    FILE_MAP_READ, MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    OpenFileMappingA, UnmapViewOfFile, VirtualQuery,
};
use windows::core::s;

/// A read-only view of the iRacing shared memory.
pub struct IracingMemory {
    mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    view_bytes: usize,
}

impl IracingMemory {
    /// Returns an error if iRacing does not run.
    pub fn open() -> Result<Self> {
        // SAFETY: The name is a string with a zero at the end.
        let mapping =
            unsafe { OpenFileMappingA(FILE_MAP_READ.0, false, s!("Local\\IRSDKMemMapFileName")) }
                .context("Cannot open the iRacing shared memory. Make sure that iRacing runs.")?;

        // SAFETY: `mapping` is an open file mapping. A size of 0 maps all of it.
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0) };
        // From here, `drop` closes the handle and the view.
        let mut memory = Self {
            mapping,
            view,
            view_bytes: 0,
        };
        ensure!(
            !view.Value.is_null(),
            "Cannot map the iRacing shared memory"
        );

        let mut region = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: `region` is a valid buffer of the size that the call gets.
        let written = unsafe {
            VirtualQuery(
                Some(view.Value.cast_const()),
                &mut region,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        ensure!(
            written != 0,
            "Cannot get the size of the iRacing shared memory"
        );
        memory.view_bytes = region.RegionSize;
        Ok(memory)
    }
}

impl SharedMemory for IracingMemory {
    fn read(&self, offset: usize, length: usize) -> Result<Vec<u8>> {
        offset
            .checked_add(length)
            .filter(|&end| end <= self.view_bytes)
            .ok_or_else(|| {
                anyhow!(
                    "The iRacing shared memory has {} bytes, and the header points to {length} \
                     bytes at {offset}",
                    self.view_bytes
                )
            })?;
        let mut bytes = vec![0; length];
        // SAFETY: The source is in the view, because of the check above, and the view stays mapped
        // while `self` lives. The destination is a new buffer of `length` bytes. iRacing can write
        // to the source during the copy. All bit patterns are valid for `u8`, and `IrSdkClient`
        // finds and discards a row that changed.
        unsafe {
            core::ptr::copy_nonoverlapping(
                self.view.Value.cast_const().cast::<u8>().add(offset),
                bytes.as_mut_ptr(),
                length,
            );
        }
        Ok(bytes)
    }
}

impl Drop for IracingMemory {
    fn drop(&mut self) {
        if !self.view.Value.is_null() {
            // SAFETY: `view` came from `MapViewOfFile`, and no reference to it exists.
            unsafe { UnmapViewOfFile(self.view) }.ok();
        }
        // SAFETY: `mapping` came from `OpenFileMappingA`, and only `drop` closes it.
        unsafe { CloseHandle(self.mapping) }.ok();
    }
}

// SAFETY: The handle and the view belong to the process and not to a thread, and `IracingMemory`
// only reads from the view.
unsafe impl Send for IracingMemory {}
