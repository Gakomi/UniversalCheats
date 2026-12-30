//! Reads the game's own memory with checks, so that a wrong guess about its
//! layout finds nothing instead of crashing it.
use std::{ffi::c_void, ops::Range};
use windows_sys::Win32::System::{
    Diagnostics::Debug::ReadProcessMemory,
    Memory::{
        MEM_COMMIT, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
        VirtualQuery,
    },
    Threading::GetCurrentProcess,
};

pub const WORD: usize = size_of::<usize>();

fn copy_to(address: usize, data: &mut [u8]) -> bool {
    let mut done = 0;
    // SAFETY: the system checks the address, and the buffer is ours.
    let read = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const c_void,
            data.as_mut_ptr().cast(),
            data.len(),
            &mut done,
        )
    };
    address > 0xffff && read != 0 && done == data.len()
}

pub fn bytes<const N: usize>(address: usize) -> Option<[u8; N]> {
    let mut data = [0; N];
    copy_to(address, &mut data).then_some(data)
}

pub fn pointer(address: usize) -> Option<usize> {
    bytes(address).map(usize::from_le_bytes)
}

pub fn number(address: usize) -> Option<i32> {
    bytes(address).map(i32::from_le_bytes)
}

pub fn text(address: usize) -> Option<String> {
    let mut out = Vec::new();
    while out.len() < 128 {
        let [byte] = bytes(address + out.len())?;
        if byte == 0 {
            return String::from_utf8(out).ok().filter(|s| !s.is_empty());
        }
        if !(32..127).contains(&byte) {
            return None;
        }
        out.push(byte);
    }
    None
}

/// A program or library in memory.
#[derive(Clone)]
pub struct Image {
    pub whole: Range<usize>,
    pub code: Range<usize>,
    pub constants: Range<usize>,
    pub variables: Range<usize>,
}

impl Image {
    pub fn at(base: usize) -> Option<Self> {
        let word = |at: usize| bytes(at).map(|b| u32::from_le_bytes(b) as usize);
        let header = base + word(base + 0x3c)?;
        let sections = u16::from_le_bytes(bytes(header + 6)?);
        let optional = u16::from_le_bytes(bytes(header + 20)?);
        let section = |name: &[u8; 8]| {
            let at = (0..usize::from(sections))
                .map(|i| header + 24 + usize::from(optional) + i * 40)
                .find(|at| bytes(*at) == Some(*name))?;
            let start = base + word(at + 12)?;
            Some(start..start + word(at + 8)?)
        };
        Some(Self {
            whole: base..base + word(header + 0x50)?,
            code: section(b".text\0\0\0")?,
            constants: section(b".rdata\0\0")?,
            variables: section(b".data\0\0\0")?,
        })
    }

    /// A virtual function of an object whose class is in this image.
    pub fn method(&self, object: usize, index: usize) -> Option<usize> {
        let table = pointer(object).filter(|t| self.whole.contains(t))?;
        pointer(table + index * WORD).filter(|f| self.code.contains(f))
    }

    /// The table of virtual functions of a class, from the type information
    /// that the compiler leaves for it.
    pub fn table(&self, class: &str) -> Option<usize> {
        let constants = copy(&self.constants);
        let name = format!(".?AV{class}@@\0");
        let find = |range: &Range<usize>, wanted: &[u8]| {
            let data = copy(range);
            let at = data.windows(wanted.len()).position(|w| w == wanted)?;
            Some(range.start + at)
        };
        let name = find(&self.variables, name.as_bytes())
            .or_else(|| find(&self.constants, name.as_bytes()))?;
        // 64-bit programs count from their start and 32-bit ones from zero.
        let zero = if WORD == 8 { self.whole.start } else { 0 };
        let signature = u32::from(WORD == 8);
        let kind = u32::try_from(name - 2 * WORD - zero).ok()?;
        let (words, _) = constants.as_chunks::<4>();
        for (i, _) in words
            .iter()
            .enumerate()
            .filter(|(_, w)| **w == kind.to_le_bytes())
        {
            // The signature, offset 0, the type, and in 64-bit programs the
            // place of this record.
            let Some(at) = i.checked_sub(3) else { continue };
            let place = u32::try_from(self.constants.start + at * 4 - zero).ok()?;
            if words[at] != signature.to_le_bytes()
                || words[at + 1] != [0; 4]
                || (WORD == 8 && words.get(at + 5) != Some(&place.to_le_bytes()))
            {
                continue;
            }
            let record = (zero + place as usize).to_le_bytes();
            let (long, _) = constants.as_chunks::<WORD>();
            if let Some(i) = long.iter().position(|w| *w == record) {
                return Some(self.constants.start + (i + 1) * WORD);
            }
        }
        None
    }
}

/// Everything of a section. What cannot be read is zero.
pub fn copy(range: &Range<usize>) -> Vec<u8> {
    let mut data = vec![0; range.len()];
    for (i, part) in data.chunks_mut(4096).enumerate() {
        if !copy_to(range.start + i * 4096, part) {
            part.fill(0);
        }
    }
    data
}

/// Every place in the game's own data that holds this address. Takes a while.
pub fn places(wanted: usize) -> Vec<usize> {
    const PART: usize = 1 << 20;
    let wanted = wanted.to_le_bytes();
    let mut found = Vec::new();
    let mut part = vec![0; PART];
    let mut next = 0x10000;
    loop {
        let mut area = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: the size is that of the structure.
        let known =
            unsafe { VirtualQuery(next as *const c_void, &mut area, size_of_val(&area)) != 0 };
        let start = area.BaseAddress as usize;
        let Some(end) = start.checked_add(area.RegionSize).filter(|e| *e > next) else {
            return found;
        };
        if !known {
            return found;
        }
        if area.State == MEM_COMMIT
            && area.Type == MEM_PRIVATE
            && matches!(area.Protect, PAGE_READWRITE | PAGE_EXECUTE_READWRITE)
        {
            for at in (start..end).step_by(PART) {
                let part = &mut part[..PART.min(end - at)];
                if copy_to(at, part) {
                    let (words, _) = part.as_chunks::<WORD>();
                    let hits = words.iter().enumerate().filter(|(_, w)| **w == wanted);
                    found.extend(hits.map(|(i, _)| at + i * WORD));
                }
            }
        }
        next = end;
    }
}
