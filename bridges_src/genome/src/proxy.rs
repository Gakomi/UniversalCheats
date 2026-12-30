//! The functions of the real version.dll, which the game and its libraries use.
use std::{ffi::CStr, sync::OnceLock};
use windows_sys::Win32::System::{
    LibraryLoader::{GetProcAddress, LoadLibraryW},
    SystemInformation::GetSystemDirectoryW,
};

fn original(name: &CStr) -> usize {
    static LIBRARY: OnceLock<usize> = OnceLock::new();
    let library = *LIBRARY.get_or_init(|| {
        let mut path = [0u16; 320];
        // SAFETY: the length leaves room for the name after it.
        unsafe {
            let length = GetSystemDirectoryW(path.as_mut_ptr(), 260) as usize;
            if length == 0 || length >= 260 {
                return 0;
            }
            for (to, from) in path[length..]
                .iter_mut()
                .zip("\\version.dll".encode_utf16())
            {
                *to = from;
            }
            LoadLibraryW(path.as_ptr()) as usize
        }
    });
    if library == 0 {
        return 0;
    }
    // SAFETY: the library is never unloaded.
    unsafe { GetProcAddress(library as *mut _, name.as_ptr().cast()) }.map_or(0, |f| f as usize)
}

/// None of them has more than eight arguments, all of which are integers or
/// pointers. In 64-bit code it does no harm to pass on more than there are.
#[cfg(target_pointer_width = "64")]
type Function =
    unsafe extern "system" fn(usize, usize, usize, usize, usize, usize, usize, usize) -> usize;

#[cfg(target_pointer_width = "64")]
macro_rules! forward {
    ($($name:ident)*) => {$(
        #[unsafe(no_mangle)]
        #[allow(non_snake_case, clippy::too_many_arguments)]
        unsafe extern "system" fn $name(
            a: usize, b: usize, c: usize, d: usize, e: usize, f: usize, g: usize, h: usize,
        ) -> usize {
            static TARGET: OnceLock<usize> = OnceLock::new();
            let name = concat!(stringify!($name), "\0");
            let target = *TARGET.get_or_init(|| {
                original(CStr::from_bytes_with_nul(name.as_bytes()).unwrap())
            });
            if target == 0 {
                return 0;
            }
            // SAFETY: the same function with the same arguments.
            unsafe { std::mem::transmute::<usize, Function>(target)(a, b, c, d, e, f, g, h) }
        }
    )*};
}

/// In 32-bit code each function removes its own arguments, so ours only jump to
/// them and leave everything as it was.
#[cfg(target_pointer_width = "32")]
macro_rules! forward {
    ($($name:ident)*) => {$(
        #[unsafe(no_mangle)]
        #[unsafe(naked)]
        #[allow(non_snake_case)]
        unsafe extern "C" fn $name() {
            extern "C" fn find() -> usize {
                static TARGET: OnceLock<usize> = OnceLock::new();
                let name = concat!(stringify!($name), "\0");
                *TARGET.get_or_init(|| {
                    match original(CStr::from_bytes_with_nul(name.as_bytes()).unwrap()) {
                        // Without the function the game would not even start.
                        0 => std::process::abort(),
                        found => found,
                    }
                })
            }
            std::arch::naked_asm!("call {}", "jmp eax", sym find)
        }
    )*};
}

forward! {
    GetFileVersionInfoA GetFileVersionInfoByHandle GetFileVersionInfoExA GetFileVersionInfoExW
    GetFileVersionInfoSizeA GetFileVersionInfoSizeExA GetFileVersionInfoSizeExW
    GetFileVersionInfoSizeW GetFileVersionInfoW VerFindFileA VerFindFileW VerInstallFileA
    VerInstallFileW VerLanguageNameA VerLanguageNameW VerQueryValueA VerQueryValueW
}
