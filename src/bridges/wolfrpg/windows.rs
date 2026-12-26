use std::{
    ffi::c_void,
    io,
    mem::size_of,
    ops::Range,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    sync::OnceLock,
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

fn writable(info: &MEMORY_BASIC_INFORMATION) -> bool {
    const WRITABLE: u32 =
        PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
    info.State == MEM_COMMIT && info.Protect & PAGE_GUARD == 0 && info.Protect & WRITABLE != 0
}

/// One game process. The handle keeps the process ID from being reused.
pub(crate) struct Process {
    handle: OwnedHandle,
    exe: String,
    header: super::Header,
    /// Kept once found, as finding it walks the whole address space.
    image: OnceLock<super::route::Image>,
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
            header: super::Header::read(exe),
            image: OnceLock::new(),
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

    /// Every mapping up to the last address a program can use.
    fn mappings(&self) -> impl Iterator<Item = MEMORY_BASIC_INFORMATION> {
        let mut address = 0u64;
        std::iter::from_fn(move || {
            if address >= self.header.limit {
                return None;
            }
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
            let end = (info.BaseAddress as u64)
                .checked_add(info.RegionSize as u64)
                .filter(|end| size != 0 && *end > address)?;
            address = end;
            Some(info)
        })
    }

    /// Private writable memory: heaps, stacks and the game's own data section.
    pub(crate) fn regions(&self) -> io::Result<Vec<Range<u64>>> {
        const WRITABLE: u32 =
            PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
        let regions = self.mappings().filter_map(|info| {
            let start = info.BaseAddress as u64;
            let range = start..start + info.RegionSize as u64;
            let own = info.State == MEM_COMMIT
                && info.Protect & PAGE_GUARD == 0
                && info.Protect & WRITABLE != 0
                && range.end <= self.header.limit
                && (info.Type == MEM_PRIVATE || info.Type == MEM_IMAGE && self.own_image(start));
            own.then_some(range)
        });
        Ok(regions.collect())
    }

    /// Writable data of the program and its libraries, without guard pages.
    pub(crate) fn data_regions(&self) -> io::Result<Vec<Range<u64>>> {
        let regions = self.mappings().filter_map(|info| {
            let start = info.BaseAddress as u64;
            let range = start..start + info.RegionSize as u64;
            (writable(&info) && range.end <= self.header.limit).then_some(range)
        });
        Ok(regions.collect())
    }

    /// Loaded program files and libraries, the program itself first.
    pub(super) fn modules(&self) -> Vec<super::pointer::Module> {
        let read = |at: u64, buffer: &mut [u8]| self.read(at, buffer);
        let mut modules: Vec<_> = self
            .mappings()
            .filter(|info| info.Type == MEM_IMAGE && info.BaseAddress == info.AllocationBase)
            .filter_map(|info| {
                let base = info.BaseAddress as u64;
                let name = self.file_of(base);
                let size = super::Header::size(read, base)?;
                (!name.is_empty()).then(|| super::pointer::Module {
                    name,
                    range: base..base.saturating_add(size),
                    stamp: super::module_stamp(read, base),
                })
            })
            .collect();
        modules.sort_by_key(|m| (m.name.to_lowercase() != self.exe, m.range.start));
        modules
    }

    /// Writes only to committed data which the game can write to. Windows would
    /// otherwise lift the protection of a page for us.
    pub(crate) fn write_data(&self, address: u64, bytes: &[u8]) -> bool {
        let Some(end) = address.checked_add(bytes.len() as u64) else {
            return false;
        };
        let mut at = address;
        while at < end {
            match self.region_at(at) {
                Some(info) if writable(&info) => {
                    at = (info.BaseAddress as u64).saturating_add(info.RegionSize as u64);
                }
                _ => return false,
            }
        }
        self.write(address, bytes)
    }

    fn region_at(&self, address: u64) -> Option<MEMORY_BASIC_INFORMATION> {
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
        (size != 0).then_some(info)
    }

    /// Where the program file is loaded.
    pub(super) fn image(&self) -> Option<super::route::Image> {
        if let Some(image) = self.image.get() {
            return Some(image.clone());
        }
        let image = self.find_image()?;
        Some(self.image.get_or_init(|| image).clone())
    }

    fn find_image(&self) -> Option<super::route::Image> {
        let mut images = self.mappings().filter(|info| info.Type == MEM_IMAGE);
        let first = images.find(|info| self.own_image(info.BaseAddress as u64))?;
        let base = first.AllocationBase as u64;
        let read = |at: u64, buffer: &mut [u8]| self.read(at, buffer);
        Some(super::route::Image {
            range: base..base + super::Header::size(read, base)?,
            stamp: self.header.stamp,
            wide: self.header.wide,
            android: false,
        })
    }

    /// Whether an image section belongs to the game and not to a library.
    fn own_image(&self, address: u64) -> bool {
        self.file_of(address).to_lowercase() == self.exe
    }

    /// Name of the file which is mapped at an address.
    fn file_of(&self, address: u64) -> String {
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
            .unwrap_or_default()
            .to_owned()
    }

    /// Bytes read from the start of `buffer`. Zero if nothing is mapped there.
    pub(crate) fn read(&self, address: u64, buffer: &mut [u8]) -> usize {
        let mut count = 0;
        // SAFETY: the buffer is writable for its whole length. An invalid
        // address in the other process only makes the call fail, and `count`
        // has what was read before it.
        unsafe {
            ReadProcessMemory(
                self.handle.as_raw_handle(),
                address as *const c_void,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut count,
            )
        };
        count.min(buffer.len())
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
