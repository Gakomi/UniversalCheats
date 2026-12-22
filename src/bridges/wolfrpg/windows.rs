use std::{
    ffi::c_void,
    io,
    mem::size_of,
    ops::Range,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
};
use windows_sys::Win32::{
    Foundation::ERROR_ACCESS_DENIED,
    System::{
        Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory},
        Memory::{
            MEM_COMMIT, MEM_IMAGE, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE,
            PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQueryEx,
        },
        ProcessStatus::GetMappedFileNameW,
        Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION,
            PROCESS_VM_READ, PROCESS_VM_WRITE,
        },
    },
};

/// One game process. The handle keeps the process ID from being reused.
pub(crate) struct Process {
    handle: OwnedHandle,
    exe: String,
    limit: u64,
}

impl Process {
    pub(crate) fn open(pid: u32, exe: &Path) -> io::Result<Self> {
        let access =
            PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_VM_OPERATION;
        // SAFETY: plain values only. The result is checked below.
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if handle.is_null() {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                return Err(io::Error::other(
                    "Windows denied access to the game's memory. If the game runs as administrator, start UniversalCheats as administrator too.",
                ));
            }
            return Err(error);
        }
        Ok(Self {
            // SAFETY: a valid new handle that nothing else owns.
            handle: unsafe { OwnedHandle::from_raw_handle(handle) },
            exe: exe
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase(),
            limit: super::address_limit(exe),
        })
    }

    pub(crate) fn alive(&self) -> bool {
        const RUNNING: u32 = 259;
        let mut code = 0;
        // SAFETY: valid handle and output pointer.
        unsafe {
            GetExitCodeProcess(self.handle.as_raw_handle(), &mut code) != 0 && code == RUNNING
        }
    }

    /// Unknown. Games that close their window but never end are a Wine problem.
    pub(crate) fn has_window(&self) -> Option<bool> {
        None
    }

    pub(crate) fn kill(&self) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Private writable memory: heaps, stacks and the game's own data section.
    pub(crate) fn regions(&self) -> io::Result<Vec<Range<u64>>> {
        let mut regions = Vec::new();
        let mut address = 0u64;
        while address < self.limit {
            // SAFETY: the structure is plain data and valid when zeroed.
            let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: `info` is writable and its size is passed along.
            let size = unsafe {
                VirtualQueryEx(
                    self.handle.as_raw_handle(),
                    address as *const c_void,
                    &mut info,
                    size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            if size == 0 {
                break;
            }
            let start = info.BaseAddress as u64;
            let Some(end) = start
                .checked_add(info.RegionSize as u64)
                .filter(|end| *end > address)
            else {
                break;
            };
            let writable = info.Protect & PAGE_GUARD == 0
                && info.Protect
                    & (PAGE_READWRITE
                        | PAGE_WRITECOPY
                        | PAGE_EXECUTE_READWRITE
                        | PAGE_EXECUTE_WRITECOPY)
                    != 0;
            if info.State == MEM_COMMIT
                && writable
                && end <= self.limit
                && (info.Type == MEM_PRIVATE || info.Type == MEM_IMAGE && self.own_image(start))
            {
                regions.push(start..end);
            }
            address = end;
        }
        Ok(regions)
    }

    /// Whether an image section belongs to the game and not to a library.
    fn own_image(&self, address: u64) -> bool {
        let mut name = [0u16; 1024];
        // SAFETY: the buffer is writable and its length is passed along.
        let length = unsafe {
            GetMappedFileNameW(
                self.handle.as_raw_handle(),
                address as *const c_void,
                name.as_mut_ptr(),
                name.len() as u32,
            )
        } as usize;
        String::from_utf16_lossy(&name[..length.min(name.len())])
            .rsplit('\\')
            .next()
            .is_some_and(|file| file.to_lowercase() == self.exe)
    }

    /// Bytes read from the start of `buffer`. Zero if nothing is mapped there.
    pub(crate) fn read(&self, address: u64, buffer: &mut [u8]) -> usize {
        let mut count = 0;
        // SAFETY: the buffer is writable for its whole length. An invalid
        // address in the other process only makes the call fail.
        let ok = unsafe {
            ReadProcessMemory(
                self.handle.as_raw_handle(),
                address as *const c_void,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut count,
            )
        };
        if ok == 0 { 0 } else { count }
    }

    pub(crate) fn write(&self, address: u64, bytes: &[u8]) -> bool {
        let mut count = 0;
        // SAFETY: as in `read`. The caller checked that the game may write here.
        let ok = unsafe {
            WriteProcessMemory(
                self.handle.as_raw_handle(),
                address as *const c_void,
                bytes.as_ptr().cast(),
                bytes.len(),
                &mut count,
            )
        };
        ok != 0 && count == bytes.len()
    }
}
