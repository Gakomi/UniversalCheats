//! Finds functions of the engine by their code, which is the same in every
//! version seen so far, while their addresses are not.
use std::collections::HashMap;

/// Where a relative address of an instruction leads.
pub fn target(code: &[u8], at: usize) -> usize {
    let offset = i32::from_le_bytes(code[at..at + 4].try_into().unwrap());
    (at + 4).wrapping_add_signed(offset as isize)
}

/// Offset of the function that returns the player, which is short:
///
/// ```text
/// lea rcx, [session]; jmp player     player: add rcx, 0x10; jmp entity
///                                    entity: mov rcx, [rcx]; test rcx, rcx …
/// ```
///
/// Two others in the game look like it, but only this one is used everywhere.
pub fn find_player(code: &[u8]) -> Option<usize> {
    let mut found: HashMap<usize, usize> = HashMap::new();
    for at in 0..code.len().saturating_sub(12) {
        if code[at..at + 3] != [0x48, 0x8d, 0x0d] || code[at + 7] != 0xe9 {
            continue;
        }
        let player = target(code, at + 8);
        let Some([0x48, 0x83, 0xc1, 0x10, 0xe9, ..]) = code.get(player..player + 9) else {
            continue;
        };
        let entity = target(code, player + 5);
        if code.get(entity..entity + 7) == Some(&[0x48, 0x8b, 0x09, 0x48, 0x85, 0xc9, 0x74]) {
            found.insert(at, 0);
        }
    }
    for at in 0..code.len().saturating_sub(5) {
        if code[at] == 0xe8
            && let Some(calls) = found.get_mut(&target(code, at + 1))
        {
            *calls += 1;
        }
    }
    let mut often = found.into_iter().filter(|(_, calls)| *calls >= 50);
    let (at, _) = often.next()?;
    often.next().is_none().then_some(at)
}

/// The place of a function in the table of an object.
fn place(code: &[u8]) -> Option<usize> {
    let place = u32::from_le_bytes(*code.first_chunk()?) as usize;
    (place.is_multiple_of(8) && place < 0x1000).then_some(place)
}

/// The number of a skill and the place of the virtual function which gets it.
/// The getter of each skill's property is only a call of that function:
///
/// ```text
/// mov rax, [rcx]; mov edx, number; jmp [rax + place]
/// ```
pub fn skill_getter(code: &[u8]) -> Option<(i32, usize)> {
    let code = code.strip_prefix(&[0x48, 0x8b, 0x01, 0xba])?;
    let (number, code) = code.split_first_chunk()?;
    let code = code.strip_prefix(&[0x48, 0xff, 0xa0])?;
    Some((i32::from_le_bytes(*number), place(code)?))
}

/// The same for its setter, which first loads the new value:
///
/// ```text
/// mov r8d, [rdx]; mov edx, number; mov rax, [rcx]; jmp [rax + place]
/// ```
///
/// ELEX has the two in the middle the other way round.
pub fn skill_setter(code: &[u8]) -> Option<(i32, usize)> {
    const TABLE: &[u8] = &[0x48, 0x8b, 0x01];
    let code = code.strip_prefix(&[0x44, 0x8b, 0x02])?;
    let early = code.strip_prefix(TABLE);
    let code = early.unwrap_or(code).strip_prefix(&[0xba])?;
    let (number, code) = code.split_first_chunk()?;
    let code = match early {
        Some(_) => code,
        None => code.strip_prefix(TABLE)?,
    };
    let code = code.strip_prefix(&[0x48, 0xff, 0xa0])?;
    Some((i32::from_le_bytes(*number), place(code)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative(code: &mut [u8], at: usize, to: usize) {
        let offset = to as i32 - (at as i32 + 4);
        code[at..at + 4].copy_from_slice(&offset.to_le_bytes());
    }

    #[test]
    fn only_the_player_function_in_use_counts() {
        let mut code = vec![0xcc; 4096];
        code[64..73].copy_from_slice(&[0x48, 0x83, 0xc1, 0x10, 0xe9, 0, 0, 0, 0]);
        relative(&mut code, 69, 128);
        code[128..135].copy_from_slice(&[0x48, 0x8b, 0x09, 0x48, 0x85, 0xc9, 0x74]);
        for at in [256, 512] {
            code[at..at + 8].copy_from_slice(&[0x48, 0x8d, 0x0d, 0, 0, 0, 0, 0xe9]);
            relative(&mut code, at + 8, 64);
        }
        assert_eq!(find_player(&code), None);
        for i in 0..60 {
            code[1024 + i * 8] = 0xe8;
            relative(&mut code, 1025 + i * 8, 512);
        }
        assert_eq!(find_player(&code), Some(512));
    }

    #[test]
    fn skills_are_read_from_their_functions() {
        let get = [
            0x48, 0x8b, 1, 0xba, 6, 0, 0, 0, 0x48, 0xff, 0xa0, 0x10, 2, 0, 0, 0xcc,
        ];
        assert_eq!(skill_getter(&get), Some((6, 0x210)));
        assert_eq!(skill_setter(&get), None);
        let set = [
            0x44, 0x8b, 2, 0xba, 6, 0, 0, 0, 0x48, 0x8b, 1, 0x48, 0xff, 0xa0, 0x28, 2, 0, 0, 0xcc,
        ];
        assert_eq!(skill_setter(&set), Some((6, 0x228)));
        assert_eq!(skill_setter(&set[..16]), None);
        let elex = [
            0x44, 0x8b, 2, 0x48, 0x8b, 1, 0xba, 6, 0, 0, 0, 0x48, 0xff, 0xa0, 8, 2, 0, 0, 0xcc,
        ];
        assert_eq!(skill_setter(&elex), Some((6, 0x208)));
        assert_eq!(skill_getter(&[0xcc; 16]), None);
    }

    /// `UC_GENOME_EXES` lists programs, separated by colons.
    #[test]
    #[ignore = "needs installed games"]
    fn installed_games_have_every_function() {
        for path in std::env::var("UC_GENOME_EXES").unwrap().split(':') {
            let file = std::fs::read(path).unwrap();
            let word =
                |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
            let header = word(0x3c);
            let section = header + 24 + (word(header + 20) & 0xffff);
            assert_eq!(&file[section..section + 6], b".text\0");
            let (start, from) = (word(section + 12), word(section + 20));
            let code = &file[from..from + word(section + 8)];
            // Without it the player is found in the memory.
            let player = find_player(code).map(|at| at + start);
            // Experience has number 6 in all of them. A bonus on it can have
            // functions of its own.
            let find = |f: fn(&[u8]) -> Option<(i32, usize)>| {
                let mut all: Vec<_> = code.windows(24).filter_map(f).collect();
                all.retain(|(number, _)| *number == 6);
                all.sort();
                all.dedup();
                assert!(!all.is_empty());
                all
            };
            let (get, set) = (find(skill_getter), find(skill_setter));
            println!("{path}: {player:#x?} {get:x?} {set:x?}");
        }
    }
}
