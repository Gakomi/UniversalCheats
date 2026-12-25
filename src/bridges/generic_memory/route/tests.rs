use super::*;

/// An Unreal game in which the amount of an item is kept as the real ones do:
/// program → player → map by kind → map by item → item. Every start gives it
/// other addresses.
struct Game {
    image: Image,
    base: u64,
    heap: Vec<u8>,
    data: Vec<u8>,
    /// Where the amount is.
    amount: u64,
    /// The variable of the program with a pointer to the player.
    player: u64,
}

const DATA: u64 = 0x8000;
const ITEM: u64 = 1_450_403;

impl Memory for Game {
    fn regions(&self) -> io::Result<Vec<Range<u64>>> {
        let data = self.image.range.start + DATA;
        Ok(vec![
            self.base..self.base + self.heap.len() as u64,
            data..data + self.data.len() as u64,
        ])
    }

    fn read(&self, address: u64, buffer: &mut [u8]) -> usize {
        let data = self.image.range.start + DATA;
        for (start, bytes) in [(self.base, &self.heap), (data, &self.data)] {
            if let Some(at) = address.checked_sub(start).map(|at| at as usize)
                && at < bytes.len()
            {
                let count = buffer.len().min(bytes.len() - at);
                buffer[..count].copy_from_slice(&bytes[at..at + count]);
                return count;
            }
        }
        0
    }
}

impl Game {
    fn put(&mut self, address: u64, bytes: &[u8]) {
        let data = self.image.range.start + DATA;
        let (start, all) = if (data..data + self.data.len() as u64).contains(&address) {
            (data, &mut self.data)
        } else {
            (self.base, &mut self.heap)
        };
        all[(address - start) as usize..][..bytes.len()].copy_from_slice(bytes);
    }

    fn long(&mut self, address: u64, value: u64) {
        self.put(address, &value.to_le_bytes());
    }

    /// A header at `at` for the entries at `data`: key, content, next, bucket.
    fn map(&mut self, at: u64, data: u64, stride: u64, keys: &[Option<u64>]) {
        let count = keys.len() as u32;
        let size = if count < 4 {
            1
        } else {
            count.next_power_of_two()
        };
        let used = keys.iter().enumerate();
        let bits = used.fold(0u64, |bits, (i, key)| bits | u64::from(key.is_some()) << i);
        self.long(at, data);
        self.put(at + 8, &count.to_le_bytes());
        self.put(at + 12, &(count + 2).to_le_bytes());
        self.long(at + 0x10, bits);
        self.put(at + 0x28, &count.to_le_bytes());
        self.put(at + 0x2c, &128u32.to_le_bytes());
        let free = keys.iter().filter(|key| key.is_none()).count() as u32;
        self.put(at + 0x34, &free.to_le_bytes());
        self.long(at + 0x40, if size > 1 { self.base } else { 0 });
        self.put(at + 0x48, &size.to_le_bytes());
        let bucket = |key: &Option<u64>| key.map(|key| key as u32 & (size - 1));
        for (i, key) in keys.iter().enumerate() {
            let end = data + (i as u64 + 1) * stride - 8;
            // The one before it in the same bucket.
            let next = keys[..i].iter().rposition(|k| bucket(k) == bucket(key));
            let next = next.map_or(-1, |next| next as i32);
            self.put(end, &next.to_le_bytes());
            self.put(end + 4, &bucket(key).unwrap_or(0).to_le_bytes());
        }
    }

    fn start(image: u64, base: u64, shift: u64, items: &[Option<u64>]) -> Self {
        let mut game = Self {
            image: Image {
                range: image..image + 0x10000,
                stamp: 7,
                wide: true,
                android: false,
            },
            base,
            heap: vec![0; 0x40000],
            data: vec![0; 0x4000],
            amount: 0,
            player: image + DATA + 0x520,
        };
        let at = |offset: u64| base + 0x1000 + shift + offset;
        // The class of classes, and the class of the player with its size.
        let (meta, class, player) = (at(0), at(0x400), at(0x1000));
        for (object, kind, code) in [
            (meta, meta, 0x200),
            (class, meta, 0x200),
            (player, class, 0x100),
        ] {
            game.long(object, image + code);
            game.long(object + 0x10, kind);
        }
        game.put(class + 0x58, &0xc00u32.to_le_bytes());
        game.put(class + 0x5c, &8u32.to_le_bytes());
        // Something points into the middle of the player, too.
        game.long(at(0x3000), player + 0xa00);

        let (kinds, own) = (at(0x4000), at(0x6000));
        game.map(
            player + 0xac0,
            kinds,
            0x60,
            &[Some(0), Some(1), Some(2), Some(3), Some(4)],
        );
        for kind in 0..5 {
            // The seven bytes behind the key were never set.
            game.long(kinds + kind * 0x60, kind | (0x51ab_3300 + shift) << 8);
        }
        let entry = kinds + 3 * 0x60 + 8;
        game.map(entry, own, 0x20, items);
        for (i, item) in items.iter().enumerate() {
            let object = at(0x9000 + 0x100 * i as u64);
            let place = own + i as u64 * 0x20;
            game.long(place, item.unwrap_or(ITEM));
            if item.is_some() {
                game.long(place + 8, object + 0x10);
                game.long(object, image + 0x300);
                game.long(object + 0x10, item.unwrap());
                game.long(object + 0x20, 600 + i as u64);
            }
            if *item == Some(ITEM) {
                game.amount = object + 0x20;
            }
        }
        game.long(game.player, player);
        game
    }

    fn find(&self) -> Routes {
        let (progress, cancel) = Default::default();
        let found = find(self, &self.image, self.amount, &progress, &cancel);
        found.unwrap().unwrap()
    }

    fn resolve(&self, routes: &Routes) -> Option<u64> {
        routes.resolve(self, &self.image, &mut Hints::default())
    }
}

fn items(all: &[u64]) -> Vec<Option<u64>> {
    all.iter().map(|id| (*id != 0).then_some(*id)).collect()
}

#[test]
fn a_value_is_found_again_after_a_restart() {
    let first = Game::start(0x1_4000_0000, 0x10_0000, 0, &items(&[7, 9, ITEM, 12, 20]));
    let routes = first.find();
    // By key, although the key of the outer map is only one byte.
    let text = routes.to_string();
    assert_eq!(text, "7|8520>100*ac0>[3:1/60]8>[1450403:4/20]8>10");
    assert_eq!(text.parse(), Ok(routes.clone()));
    assert_eq!(first.resolve(&routes), Some(first.amount));

    // Other addresses, more items in another order, and a free entry which
    // still has the key.
    let order = items(&[0, 30, 7, 9, 12, 20, 31, 0, ITEM]);
    let mut second = Game::start(0x7ff6_0000_0000, 0x55_0000, 0x340, &order);
    assert_ne!(second.amount, first.amount);
    assert_eq!(second.resolve(&routes), Some(second.amount));

    // Without the item, before a save is loaded, or with another class there.
    let without = Game::start(0x7ff6_0000_0000, 0x55_0000, 0x340, &items(&[0, 30, 7, 9]));
    assert_eq!(without.resolve(&routes), None);
    let player = second.pointer(second.player);
    second.long(player, second.image.range.start + 0x108);
    assert_eq!(second.resolve(&routes), None);
    second.long(second.player, 0);
    assert_eq!(second.resolve(&routes), None);

    // An update moves everything.
    let mut updated = first;
    updated.image.stamp = 8;
    assert!(!routes.fit(&updated.image) && updated.resolve(&routes).is_none());
}

impl Game {
    fn pointer(&self, address: u64) -> u64 {
        let mut bytes = [0; 8];
        assert_eq!(self.read(address, &mut bytes), 8);
        u64::from_le_bytes(bytes)
    }
}

/// Windows of the game point to the item as well, but not for long.
#[test]
fn routes_with_a_key_win_against_those_of_a_window() {
    let mut game = Game::start(0x1_4000_0000, 0x10_0000, 0, &items(&[7, 9, ITEM, 12]));
    let (window, object) = (0x13_0000, game.amount - 0x10);
    game.long(window, 0x1_4000_0000 + 0x400);
    game.long(window + 0x20, object);
    game.long(0x1_4000_0000 + DATA + 0x1000, window);
    let routes = game.find();
    assert_eq!(routes.all.len(), 1, "{routes}");
    game.long(window + 0x20, 0x13_1000);
    assert_eq!(game.resolve(&routes), Some(game.amount));
}

/// Routes which can only be wrong together count once.
#[test]
fn most_independent_routes_decide() {
    let mut game = Game::start(0x1_4000_0000, 0x10_0000, 0, &items(&[7]));
    let data = 0x1_4000_0000 + DATA;
    let (window, other, value) = (0x13_0000, 0x13_1000, 0x13_2000);
    for i in 0..3 {
        game.long(data + 0x1000 + i * 8, window);
    }
    game.long(window + 0x20, other);
    game.long(data + 0x1100, value);
    game.long(data + 0x1200, value);
    let text = "7|9000>20>10|9008>20>10|9010>20>10|9100>10|9200>10";
    assert_eq!(game.resolve(&text.parse().unwrap()), Some(value + 0x10));
}

#[test]
fn a_value_of_the_program_itself_needs_no_pointer() {
    let mut game = Game::start(0x1_4000_0000, 0x10_0000, 0, &items(&[7]));
    game.amount = game.player + 0x40;
    assert_eq!(game.find().to_string(), "7|8560");
    // Nothing leads to this one.
    let (progress, cancel) = Default::default();
    let lost = find(&game, &game.image, 0x13_8000, &progress, &cancel);
    assert_eq!(lost.unwrap(), None);
}

#[test]
fn damaged_paths_are_refused() {
    for text in [
        "",
        "7",
        "7|",
        "x|8520",
        "7|8520>",
        "7|8520>[1:2/60]8",
        "7|8520>[1:4/0]8",
        "7|8520>[1:4/60",
        "7|8520>-1",
        "7|8520>zz*10",
    ] {
        assert!(text.parse::<Routes>().is_err(), "{text}");
    }
    // Far away numbers lead nowhere instead of overflowing.
    let game = Game::start(0x1_4000_0000, 0x10_0000, 0, &items(&[ITEM]));
    for text in ["7|ffffffffffffffff", "7|8520>ffffffffffffffff>1"] {
        assert_eq!(game.resolve(&text.parse().unwrap()), None, "{text}");
    }
}

impl Game {
    /// Without anything in it.
    fn empty(base: u64, wide: bool) -> Self {
        let image = 0x40_0000;
        Self {
            image: Image {
                range: image..image + 0x10000,
                stamp: 7,
                wide,
                android: false,
            },
            base,
            heap: vec![0; 0x40000],
            data: vec![0; 0x4000],
            amount: 0,
            player: image + DATA + 0x520,
        }
    }

    fn word(&mut self, address: u64, value: u64) {
        let size = if self.image.wide { 8 } else { 4 };
        self.put(address, &value.to_le_bytes()[..size]);
    }

    /// A `std::map` at `at` as Microsoft's compiler makes it, with its end node
    /// at `end`. Each node is given with its key, by which they are sorted.
    fn tree(&mut self, at: u64, end: u64, nodes: &[(u64, u32)]) {
        let word = if self.image.wide { 8 } else { 4 };
        let mut open = vec![(0, nodes.len(), end)];
        let mut root = end;
        while let Some((from, to, parent)) = open.pop() {
            let middle = (from + to) / 2;
            let Some(&(node, key)) = nodes.get(middle) else {
                break;
            };
            if parent == end {
                root = node;
            }
            for (i, (from, to)) in [(from, middle), (middle + 1, to)].into_iter().enumerate() {
                let child = if from < to {
                    nodes[(from + to) / 2].0
                } else {
                    end
                };
                self.word(node + 2 * i as u64 * word, child);
                if from < to {
                    open.push((from, to, node));
                }
            }
            self.word(node + word, parent);
            // Black, and what was never set behind the flags and the key.
            self.put(node + 3 * word, &[1, 0, 0x74, 0]);
            self.put(node + 4 * word, &key.to_le_bytes());
            if self.image.wide {
                self.put(node + 0x24, &(node as u32 ^ 0x0053_0000).to_le_bytes());
            }
        }
        let ends = [nodes.first(), nodes.last()].map(|node| node.map_or(end, |node| node.0));
        for (i, link) in [ends[0], root, ends[1]].into_iter().enumerate() {
            self.word(end + i as u64 * word, link);
        }
        self.put(end + 3 * word, &[1, 1]);
        self.word(at, end);
        self.word(at + word, nodes.len() as u64);
    }

    /// program → player with functions → `std::map` by item → amount.
    fn stock(base: u64, wide: bool, items: &[u32]) -> Self {
        let mut game = Self::empty(base, wide);
        let (word, player, end) = (if wide { 8 } else { 4 }, base + 0x2000, base + 0x3000);
        game.word(game.player, player);
        game.word(player, game.image.range.start + 0x100);
        // Later items have lower addresses.
        let places = items.iter().rev().enumerate();
        let mut nodes: Vec<_> = places
            .map(|(i, key)| (base + 0x4000 + i as u64 * 0x100, *key))
            .collect();
        nodes.reverse();
        game.tree(player + 0x90, end, &nodes);
        for (node, key) in nodes {
            let object = node + 0x8000;
            let own = 5 * word + if wide { 0 } else { 4 };
            game.word(node + own, object);
            game.word(object, game.image.range.start + 0x200);
            game.put(object + 0x10, &(key % 1000).to_le_bytes());
            if u64::from(key) == ITEM {
                game.amount = object + 0x10;
            }
        }
        game
    }
}

#[test]
fn standard_maps_are_followed_by_key() {
    let id = ITEM as u32;
    for (wide, text) in [
        (true, "7|8520>100*90>[1450403:4@20]28>200*10"),
        (false, "7|8520>100*90>[1450403:4@10]18>200*10"),
    ] {
        let mut first = Game::stock(0x10_0000, wide, &[5, 70, id - 1, id, id + 1, id + 9]);
        let routes = first.find();
        assert_eq!(routes.to_string(), text);
        assert_eq!(text.parse(), Ok(routes.clone()));

        let more: Vec<u32> = (0..90).map(|i| i * 7).chain([id - 3, id, id + 2]).collect();
        let mut second = Game::stock(0x55_0000, wide, &more);
        assert_ne!(first.amount, second.amount);
        let mut hints = Hints::default();
        for _ in 0..2 {
            let found = routes.resolve(&second, &second.image, &mut hints);
            assert_eq!(found, Some(second.amount));
        }
        // Another save was loaded, and the old map is still there.
        let (player, end) = (0x55_2000, 0x58_0000);
        second.tree(player + 0x90, end, &[(0x58_1000, 3), (0x58_1100, id)]);
        let own = if wide { 0x28 } else { 0x18 };
        second.word(0x58_1100 + own, 0x58_2000);
        second.word(0x58_2000, second.image.range.start + 0x200);
        let found = routes.resolve(&second, &second.image, &mut hints);
        assert_eq!(found, Some(0x58_2010));
        // The last one was used up. Its node still has the key.
        second.tree(player + 0x90, end, &[(0x58_1000, 3)]);
        assert_eq!(routes.resolve(&second, &second.image, &mut hints), None);
        second.tree(player + 0x90, end, &[]);
        assert_eq!(routes.resolve(&second, &second.image, &mut hints), None);
        // A damaged map must not be followed forever.
        first.word(0x10_4000 + if wide { 0x10 } else { 8 }, 0x10_3000);
        first.word(0x10_4000, 0x10_4000);
        first.resolve(&routes);
    }
}

/// The start of an allocation of a shared object is never passed, and zeros
/// are no chain of a map.
#[test]
fn blocks_end_at_the_next_shared_object() {
    let mut game = Game::empty(0x10_0000, true);
    let (block, control, holder) = (0x10_1000, 0x10_1040, 0x10_2000);
    game.word(game.player, block);
    game.word(control, game.image.range.start + 0x100);
    game.put(control + 8, &[1, 0, 0, 0, 1, 0, 0, 0]);
    game.word(control + 0x10, game.image.range.start + 0x200);
    game.word(holder + 0x18, control + 0x10);
    game.word(holder + 0x20, control);
    game.word(game.player + 0x100, holder);
    game.amount = control + 0x20;
    assert_eq!(game.find().to_string(), "7|8620>18>200*10");

    // Two keys of twelve bytes each, and nothing behind them.
    let (header, data) = (game.player + 0x200, 0x10_5000);
    game.map(header, data, 12, &[Some(1), Some(4)]);
    game.put(data + 4, &1i32.to_le_bytes());
    game.put(data, &1u32.to_le_bytes());
    game.put(data + 12, &4u32.to_le_bytes());
    game.word(data + 0xc8, 0x10_6000);
    let view = View {
        memory: &game,
        image: &game.image,
    };
    let map = view.map(header).unwrap();
    assert_eq!(view.keyed(&map, 0xc8, true), None);
    assert!(view.keyed(&map, 12, false).is_none());
}
