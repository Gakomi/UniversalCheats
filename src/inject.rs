//! Loads our library into a running game, 32-bit or 64-bit. The address of
//! `LoadLibraryW` is read from the game's own `kernel32.dll`, so no helper
//! program of the game's word size is needed.
use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    System::{
        Diagnostics::{
            Debug::{ReadProcessMemory, WriteProcessMemory},
            ToolHelp::{
                CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW,
                TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32,
            },
        },
        Memory::{MEM_COMMIT, MEM_RELEASE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx},
        Threading::{
            CreateRemoteThread, GetExitCodeThread, OpenProcess, PROCESS_CREATE_THREAD,
            PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
            WaitForSingleObject,
        },
    },
};

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: owned by this value.
        unsafe { CloseHandle(self.0) };
    }
}

/// Base addresses of the modules of a process, with their file names in lower
/// case.
pub(crate) fn modules(pid: u32) -> io::Result<Vec<(String, usize)>> {
    // SAFETY: the entry has the announced size, and the snapshot is closed.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = Handle(snapshot);
        let mut entry: MODULEENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<MODULEENTRY32W>() as u32;
        let mut found = Vec::new();
        let mut more = Module32FirstW(snapshot.0, &mut entry);
        while more != 0 {
            let end = entry.szModule.iter().position(|&c| c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szModule[..end]);
            found.push((name.to_ascii_lowercase(), entry.modBaseAddr as usize));
            more = Module32NextW(snapshot.0, &mut entry);
        }
        Ok(found)
    }
}

fn read(process: HANDLE, address: usize, bytes: &mut [u8]) -> io::Result<()> {
    let mut done = 0;
    // SAFETY: writes at most `bytes.len()` bytes into `bytes`.
    let ok = unsafe {
        ReadProcessMemory(
            process,
            address as _,
            bytes.as_mut_ptr().cast(),
            bytes.len(),
            &mut done,
        )
    };
    if ok == 0 || done != bytes.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The address of a function which a module of another process exports.
fn export(process: HANDLE, base: usize, wanted: &str) -> io::Result<usize> {
    let bytes = |at: usize| {
        let mut value = [0; 4];
        read(process, base + at, &mut value).map(|()| value)
    };
    let number = |at: usize| bytes(at).map(|v| u32::from_le_bytes(v) as usize);
    let header = number(0x3c)?;
    // The optional header is wider in 64-bit modules.
    let wide = u16::from_le_bytes(bytes(header + 24)?[..2].try_into().unwrap()) == 0x20b;
    let table = number(header + 24 + if wide { 112 } else { 96 })?;
    let count = number(table + 24)?;
    let (functions, names, ordinals) = (
        number(table + 28)?,
        number(table + 32)?,
        number(table + 36)?,
    );
    let mut name = vec![0; wanted.len() + 1];
    for index in 0..count {
        read(process, base + number(names + index * 4)?, &mut name)?;
        if name.strip_suffix(&[0]) == Some(wanted.as_bytes()) {
            let ordinal = u16::from_le_bytes(bytes(ordinals + index * 2)?[..2].try_into().unwrap());
            return Ok(base + number(functions + usize::from(ordinal) * 4)?);
        }
    }
    Err(io::Error::other(format!("The game has no {wanted}.")))
}

/// Loads `library` into the process, unless it is loaded already.
pub(crate) fn inject(pid: u32, library: &Path) -> io::Result<()> {
    let name = library
        .file_name()
        .ok_or_else(|| io::Error::other("Not a library."))?
        .to_string_lossy()
        .to_ascii_lowercase();
    let loaded = modules(pid)?;
    if loaded.iter().any(|(module, _)| *module == name) {
        return Ok(());
    }
    let kernel = loaded
        .iter()
        .find(|(module, _)| module == "kernel32.dll")
        .ok_or_else(|| io::Error::other("The game is still starting."))?
        .1;
    // SAFETY: the handles are closed, and the memory is freed once the thread
    // which reads it has ended.
    unsafe {
        let process = OpenProcess(
            PROCESS_CREATE_THREAD
                | PROCESS_QUERY_INFORMATION
                | PROCESS_VM_OPERATION
                | PROCESS_VM_READ
                | PROCESS_VM_WRITE,
            0,
            pid,
        );
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = Handle(process);
        let load = export(process.0, kernel, "LoadLibraryW")?;
        let path: Vec<u8> = library
            .as_os_str()
            .encode_wide()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let remote = VirtualAllocEx(
            process.0,
            std::ptr::null(),
            path.len(),
            MEM_COMMIT,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            return Err(io::Error::last_os_error());
        }
        let result = (|| {
            if WriteProcessMemory(
                process.0,
                remote,
                path.as_ptr().cast(),
                path.len(),
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let start: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32 =
                std::mem::transmute(load);
            let thread = CreateRemoteThread(
                process.0,
                std::ptr::null(),
                0,
                Some(start),
                remote,
                0,
                std::ptr::null_mut(),
            );
            if thread.is_null() {
                return Err(io::Error::last_os_error());
            }
            let thread = Handle(thread);
            if WaitForSingleObject(thread.0, 10_000) != WAIT_OBJECT_0 {
                return Err(io::Error::other("The game did not load the overlay."));
            }
            // The low half of the module's address, or zero.
            let mut module = 0;
            GetExitCodeThread(thread.0, &mut module);
            if module == 0 {
                return Err(io::Error::other("The game refused the overlay library."));
            }
            Ok(())
        })();
        VirtualFreeEx(process.0, remote, 0, MEM_RELEASE);
        result
    }
}
