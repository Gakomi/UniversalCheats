//! Groups of the Quick tab: headers with values and other groups below them.
//!
//! The entries stay one plain list in the order on the screen, because locks,
//! hotkeys and scripts find them by their place in it. Both kinds name the group
//! they belong to, and a group knows how many entries come before it. So a list
//! without groups looks as it always did, and an older version of the trainer
//! still reads every entry of a list that has some.
use crate::{config::QuickList, state::QuickEntry};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, HashSet};

/// How many groups can be inside of each other. More would leave no room for
/// the values on a narrow screen.
pub const DEPTH: usize = 4;
pub const NAME: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    /// Names can be the same, but this never is.
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(
        default,
        deserialize_with = "crate::config::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent: Option<u32>,
    /// Hides what is inside, and does nothing else.
    #[serde(default, deserialize_with = "crate::config::lenient")]
    pub collapsed: bool,
    /// The number of entries before it in the whole list.
    #[serde(default, deserialize_with = "crate::config::lenient")]
    pub at: usize,
}

/// Leaves out groups that cannot be read. Their entries move to the top.
pub fn readable<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Group>, D::Error> {
    let groups: Vec<serde_json::Value> = crate::config::lenient(deserializer)?;
    let groups = groups.into_iter();
    Ok(groups
        .filter_map(|group| serde_json::from_value(group).ok())
        .collect())
}

/// Something in the list: an entry by its place, or a group by its ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Node {
    Entry(usize),
    Group(u32),
}

/// A row of the list and how many groups it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub node: Node,
    pub depth: usize,
}

impl QuickList {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.groups.is_empty()
    }

    /// Everything in its order, also what is hidden.
    pub fn lines(&self) -> Vec<Line> {
        let mut lines = Vec::with_capacity(self.entries.len() + self.groups.len());
        let mut depths = HashMap::new();
        let mut groups = self.groups.iter().peekable();
        for index in 0..=self.entries.len() {
            let entry = self.entries.get(index);
            while let Some(group) = groups.next_if(|group| group.at <= index || entry.is_none()) {
                let depth = below(&depths, group.parent);
                depths.insert(group.id, depth);
                let node = Node::Group(group.id);
                lines.push(Line { node, depth });
            }
            if let Some(entry) = entry {
                let (node, depth) = (Node::Entry(index), below(&depths, entry.group));
                lines.push(Line { node, depth });
            }
        }
        lines
    }

    /// Everything that is not in a collapsed group.
    pub fn visible(&self) -> Vec<Line> {
        let mut lines = self.lines();
        let mut closed = None;
        lines.retain(|line| {
            if closed.is_some_and(|depth| line.depth > depth) {
                return false;
            }
            closed = match line.node {
                Node::Group(id) => self.group(id).filter(|group| group.collapsed),
                Node::Entry(_) => None,
            }
            .map(|_| line.depth);
            true
        });
        lines
    }

    /// Everything in a group, also in the groups inside of it.
    pub fn inside(&self, id: u32) -> Vec<Node> {
        let lines = self.lines();
        let mut lines = lines.iter().skip_while(|line| line.node != Node::Group(id));
        let Some(own) = lines.next() else {
            return Vec::new();
        };
        let inside = lines.take_while(|line| line.depth > own.depth);
        inside.map(|line| line.node).collect()
    }

    pub fn group(&self, id: u32) -> Option<&Group> {
        self.groups.iter().find(|group| group.id == id)
    }

    pub fn group_mut(&mut self, id: u32) -> Option<&mut Group> {
        self.groups.iter_mut().find(|group| group.id == id)
    }

    pub fn parent(&self, node: Node) -> Option<u32> {
        match node {
            Node::Entry(index) => self.entries.get(index)?.group,
            Node::Group(id) => self.group(id)?.parent,
        }
    }

    /// The groups around something in this group, from the inside out.
    fn around(&self, mut group: Option<u32>) -> Vec<u32> {
        let mut around = Vec::new();
        while let Some(id) = group {
            if around.contains(&id) || self.group(id).is_none() {
                break;
            }
            around.push(id);
            group = self.parent(Node::Group(id));
        }
        around
    }

    /// What is directly in a group, or at the top.
    fn beside(&self, parent: Option<u32>) -> Vec<Node> {
        let nodes = self.lines().into_iter().map(|line| line.node);
        nodes.filter(|node| self.parent(*node) == parent).collect()
    }

    /// How many groups are inside of each other here, this one included.
    fn levels(&self, node: Node) -> usize {
        let Node::Group(id) = node else { return 0 };
        let inside = self.inside(id).into_iter();
        let groups = inside.filter_map(|node| match node {
            Node::Group(inner) => Some(self.around(Some(inner)).len()),
            Node::Entry(_) => None,
        });
        let own = self.around(Some(id)).len();
        1 + groups.max().map_or(0, |deepest| deepest - own)
    }

    /// Whether something can be put into a group. A group fits neither into
    /// itself nor into what it holds.
    pub fn fits(&self, node: Node, parent: Option<u32>) -> bool {
        let around = self.around(parent);
        let own = matches!(node, Node::Group(id) if around.contains(&id));
        around.first().copied() == parent && !own && around.len() + self.levels(node) <= DEPTH
    }

    /// Whether another group fits into this one.
    pub fn has_room(&self, id: u32) -> bool {
        self.around(Some(id)).len() < DEPTH
    }

    /// Whether another group fits around something.
    pub fn wraps(&self, node: Node) -> bool {
        self.around(self.parent(node)).len() + 1 + self.levels(node) <= DEPTH
    }

    /// Moves something into a group or to the top, in front of `before` or to
    /// the end. Returns the old place of every entry, or `None` if it does not
    /// fit there.
    pub fn put(
        &mut self,
        node: Node,
        parent: Option<u32>,
        before: Option<Node>,
    ) -> Option<Vec<usize>> {
        if !self.fits(node, parent) {
            return None;
        }
        let mut nodes: Vec<_> = self.lines().into_iter().map(|line| line.node).collect();
        let from = nodes.iter().position(|other| *other == node)?;
        nodes.remove(from);
        let to = match before {
            Some(before) if before == node => from,
            Some(before) => nodes.iter().position(|other| *other == before)?,
            None => nodes.len(),
        };
        nodes.insert(to, node);
        match node {
            Node::Entry(index) => self.entries[index].group = parent,
            Node::Group(id) => self.group_mut(id)?.parent = parent,
        }
        Some(self.arrange(&nodes))
    }

    /// The place before or after the one next to it in the same group.
    pub fn neighbor(&self, node: Node, up: bool) -> Option<(Option<u32>, Option<Node>)> {
        let parent = self.parent(node);
        let beside = self.beside(parent);
        let own = beside.iter().position(|other| *other == node)?;
        if up {
            Some((parent, Some(beside[own.checked_sub(1)?])))
        } else {
            beside.get(own + 1)?;
            Some((parent, beside.get(own + 2).copied()))
        }
    }

    /// The place right after the group that something is in.
    pub fn outside(&self, node: Node) -> Option<(Option<u32>, Option<Node>)> {
        let group = Node::Group(self.parent(node)?);
        let parent = self.parent(group);
        let beside = self.beside(parent);
        let own = beside.iter().position(|other| *other == group)?;
        Some((parent, beside.get(own + 1).copied()))
    }

    /// A new group at the end of the list. Returns its ID.
    pub fn add_group(&mut self, name: &str) -> u32 {
        let id = self.free_id();
        self.groups.push(Group {
            id,
            name: name.chars().take(NAME).collect(),
            parent: None,
            collapsed: false,
            at: self.entries.len(),
        });
        id
    }

    /// Puts the groups in the order of their names, also those inside of others.
    /// Values stay where they are between them. Returns the old place of every entry.
    pub fn sort_groups(&mut self) -> Vec<usize> {
        let mut nodes: Vec<_> = self.lines().into_iter().map(|line| line.node).collect();
        let parents: HashSet<_> = self.groups.iter().map(|group| group.parent).collect();
        for parent in parents {
            let own = |node| matches!(node, Node::Group(_)) && self.parent(node) == parent;
            let places: Vec<_> = (0..nodes.len()).filter(|at| own(nodes[*at])).collect();
            let mut groups: Vec<_> = places.iter().map(|at| nodes[*at]).collect();
            groups.sort_by_cached_key(|node| match node {
                Node::Group(id) => self.group(*id).map(|group| by_name(&group.name)),
                Node::Entry(_) => None,
            });
            for (at, group) in places.into_iter().zip(groups) {
                nodes[at] = group;
            }
        }
        self.arrange(&nodes)
    }

    fn free_id(&self) -> u32 {
        let used: HashSet<u32> = self.groups.iter().map(|group| group.id).collect();
        let last = used.iter().max().copied().unwrap_or(0);
        // A file can hold the largest one.
        let next = last.checked_add(1);
        next.unwrap_or_else(|| (1..).find(|id| !used.contains(id)).unwrap())
    }

    /// Deletes a header. What was in it takes its place.
    pub fn dissolve(&mut self, id: u32) {
        let parent = self.parent(Node::Group(id));
        for entry in &mut self.entries {
            if entry.group == Some(id) {
                entry.group = parent;
            }
        }
        for group in &mut self.groups {
            if group.parent == Some(id) {
                group.parent = parent;
            }
        }
        self.groups.retain(|group| group.id != id);
    }

    /// Takes an entry out of the list.
    pub fn remove(&mut self, index: usize) -> QuickEntry {
        for group in &mut self.groups {
            group.at -= usize::from(group.at > index);
        }
        self.entries.remove(index)
    }

    /// Repairs what a damaged or edited file can hold: two groups with one ID,
    /// and parents that do not exist, are inside of their own group or are too
    /// deep. Everything stays in the list. Returns the old place of every entry.
    pub fn mend(&mut self) -> Vec<usize> {
        let mut seen = HashSet::new();
        for index in 0..self.groups.len() {
            if !seen.insert(self.groups[index].id) {
                let id = self.free_id();
                self.groups[index].id = id;
                seen.insert(id);
            }
        }
        let parents = self.groups.iter_mut().map(|group| &mut group.parent);
        let parents = parents.chain(self.entries.iter_mut().map(|entry| &mut entry.group));
        for parent in parents {
            parent.take_if(|id| !seen.contains(id));
        }
        for index in 0..self.groups.len() {
            let around = self.around(self.groups[index].parent);
            let last = around.last().map(|id| Node::Group(*id));
            // In a circle, the last one has a parent as well.
            let circle = last.is_some_and(|last| self.parent(last).is_some());
            if circle || around.len() >= DEPTH {
                self.groups[index].parent = None;
            }
        }
        let nodes: Vec<_> = self.lines().into_iter().map(|line| line.node).collect();
        self.arrange(&nodes)
    }

    /// Puts everything into this order, with each group followed by what is in
    /// it. Every parent has to exist. Returns the old place of every entry.
    fn arrange(&mut self, nodes: &[Node]) -> Vec<usize> {
        let mut inside: HashMap<Option<u32>, Vec<Node>> = HashMap::new();
        // The next one is taken from the end.
        for node in nodes.iter().rev() {
            inside.entry(self.parent(*node)).or_default().push(*node);
        }
        let mut next = inside.remove(&None).unwrap_or_default();
        let mut places = Vec::with_capacity(self.entries.len());
        let mut groups = Vec::with_capacity(self.groups.len());
        while let Some(node) = next.pop() {
            match node {
                Node::Entry(index) => places.push(index),
                Node::Group(id) => {
                    let group = self.group(id).cloned();
                    groups.extend(group.map(|group| Group {
                        at: places.len(),
                        ..group
                    }));
                    next.extend(inside.remove(&Some(id)).unwrap_or_default());
                }
            }
        }
        // Nothing may get lost, whatever happened.
        assert_eq!(places.len(), self.entries.len());
        assert_eq!(groups.len(), self.groups.len());
        let mut entries: Vec<_> = std::mem::take(&mut self.entries)
            .into_iter()
            .map(Some)
            .collect();
        let entries = places.iter().filter_map(|place| entries[*place].take());
        self.entries = entries.collect();
        self.groups = groups;
        places
    }
}

fn below(depths: &HashMap<u32, usize>, parent: Option<u32>) -> usize {
    let parent = parent.and_then(|id| depths.get(&id));
    parent.map_or(0, |depth| depth + 1)
}

/// For the order by name: capital letters do not matter, "Day 2" comes before
/// "Day 10", and groups without a name are last.
fn by_name(name: &str) -> (bool, String) {
    let name = name.trim().to_lowercase();
    let mut key = String::new();
    // Each part is a number, which can be empty, and the character after it.
    for part in name.split_inclusive(|c: char| !c.is_ascii_digit()) {
        let digits = part.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            key.extend(std::iter::repeat_n('0', NAME.saturating_sub(digits)));
        }
        key.push_str(part);
    }
    (name.is_empty(), key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bridges::Edit, state::LockKey};
    use Node::{Entry, Group as Header};

    /// `1 [Stats 2 [Deep 3] ] 4`: a word opens a group and `]` closes it.
    fn list(text: &str) -> QuickList {
        let mut list = QuickList::default();
        let mut open = Vec::new();
        for word in text.split_whitespace() {
            if word == "]" {
                open.pop();
            } else if let Some(name) = word.strip_prefix('[') {
                let id = list.add_group(name);
                list.group_mut(id).unwrap().parent = open.last().copied();
                open.push(id);
            } else {
                let mut entry = QuickEntry::new(LockKey::Variable(word.parse().unwrap()));
                entry.group = open.last().copied();
                list.entries.push(entry);
            }
        }
        let count = list.entries.len();
        assert!(list.mend().into_iter().eq(0..count));
        list
    }

    /// The same text again.
    fn text(list: &QuickList) -> String {
        let mut words = Vec::new();
        let mut depth = 0;
        for line in list.lines() {
            for _ in line.depth..depth {
                words.push("]".to_owned());
            }
            depth = line.depth;
            words.push(match line.node {
                Entry(index) => match list.entries[index].key {
                    LockKey::Variable(id) => id.to_string(),
                    _ => "?".into(),
                },
                Header(id) => {
                    depth += 1;
                    format!("[{}", list.group(id).unwrap().name)
                }
            });
        }
        words.extend((0..depth).map(|_| "]".to_owned()));
        words.join(" ")
    }

    fn id(list: &QuickList, name: &str) -> u32 {
        list.groups.iter().find(|g| g.name == name).unwrap().id
    }

    fn entry(list: &QuickList, id: u32) -> Node {
        let own = |entry: &QuickEntry| entry.key == LockKey::Variable(id);
        Entry(list.entries.iter().position(own).unwrap())
    }

    #[test]
    fn entries_and_groups_move_into_groups_and_out() {
        let mut list = list("1 2 3 [Stats ] [Items 4 ] 5");
        let (stats, items) = (id(&list, "Stats"), id(&list, "Items"));
        for number in [1, 2, 3] {
            let node = entry(&list, number);
            list.put(node, Some(stats), None).unwrap();
        }
        assert_eq!(text(&list), "[Stats 1 2 3 ] [Items 4 ] 5");
        // Within a group, between groups, and with a group inside.
        let (one, three) = (entry(&list, 1), entry(&list, 3));
        assert_eq!(list.put(three, Some(stats), Some(one)).unwrap()[0], 2);
        assert_eq!(text(&list), "[Stats 3 1 2 ] [Items 4 ] 5");
        let (one, four) = (entry(&list, 1), entry(&list, 4));
        list.put(one, Some(items), Some(four)).unwrap();
        assert_eq!(text(&list), "[Stats 3 2 ] [Items 1 4 ] 5");
        let two = entry(&list, 2);
        list.put(Header(items), Some(stats), Some(two)).unwrap();
        assert_eq!(text(&list), "[Stats 3 [Items 1 4 ] 2 ] 5");
        // Out of a group means right after it.
        let (parent, before) = list.outside(entry(&list, 4)).unwrap();
        list.put(entry(&list, 4), parent, before).unwrap();
        assert_eq!(text(&list), "[Stats 3 [Items 1 ] 4 2 ] 5");
        let (parent, before) = list.outside(Header(items)).unwrap();
        list.put(Header(items), parent, before).unwrap();
        assert_eq!(text(&list), "[Stats 3 4 2 ] [Items 1 ] 5");
        assert_eq!(list.outside(Header(items)), None);
        // A whole group past its neighbors.
        assert_eq!(list.neighbor(Header(stats), true), None);
        let (parent, before) = list.neighbor(Header(stats), false).unwrap();
        list.put(Header(stats), parent, before).unwrap();
        assert_eq!(text(&list), "[Items 1 ] [Stats 3 4 2 ] 5");
        let (parent, before) = list.neighbor(entry(&list, 5), true).unwrap();
        list.put(entry(&list, 5), parent, before).unwrap();
        assert_eq!(text(&list), "[Items 1 ] 5 [Stats 3 4 2 ]");
        assert_eq!(list.neighbor(Header(stats), false), None);
        // In front of itself is where it is.
        let own = entry(&list, 5);
        list.put(own, None, Some(own)).unwrap();
        assert_eq!(text(&list), "[Items 1 ] 5 [Stats 3 4 2 ]");
    }

    #[test]
    fn groups_never_hold_themselves() {
        let mut list = list("[A 1 [B 2 [C 3 ] ] ] [D [E ] ] 4");
        let before = text(&list);
        let [a, b, c, d, e] = ["A", "B", "C", "D", "E"].map(|name| id(&list, name));
        for (node, parent) in [
            (Header(a), a),
            (Header(a), b),
            (Header(a), c),
            (Header(b), c),
            // That would be five levels.
            (Header(d), c),
            (Header(a), e),
            // No such group.
            (Header(a), 99),
            (Entry(0), 99),
        ] {
            assert!(!list.fits(node, Some(parent)), "{node:?} {parent}");
            assert_eq!(list.put(node, Some(parent), None), None);
            assert_eq!(text(&list), before);
        }
        assert!(list.put(Header(e), Some(c), None).is_some());
        assert_eq!(text(&list), "[A 1 [B 2 [C 3 [E ] ] ] ] [D ] 4");
        assert!(list.put(Entry(0), Some(e), None).is_some());
    }

    #[test]
    fn collapsing_only_hides() {
        let mut list = list("1 [A 2 [B 3 ] 4 ] 5 [C 6 ]");
        list.entries[1].lock = Some(Edit::Variable {
            id: 2,
            value: 7.into(),
        });
        let (before, order) = (list.entries.clone(), text(&list));
        let (a, b) = (id(&list, "A"), id(&list, "B"));
        let shown = |list: &QuickList| {
            let visible = list.visible().into_iter().map(|line| line.node);
            visible.collect::<Vec<_>>()
        };
        list.group_mut(b).unwrap().collapsed = true;
        assert!(!shown(&list).contains(&Entry(2)) && shown(&list).contains(&Entry(3)));
        list.group_mut(a).unwrap().collapsed = true;
        let c = id(&list, "C");
        assert_eq!(
            shown(&list),
            [Entry(0), Header(a), Entry(4), Header(c), Entry(5)]
        );
        assert_eq!(
            list.inside(a),
            [Entry(1), Header(b), Entry(2), Entry(3)],
            "hidden, but still there"
        );
        // A collapsed group takes what it holds along.
        list.put(Header(a), None, None).unwrap();
        assert_eq!(text(&list), "1 5 [C 6 ] [A 2 [B 3 ] 4 ]");
        list.put(Header(a), None, Some(Entry(1))).unwrap();
        for group in &mut list.groups {
            group.collapsed = false;
        }
        assert_eq!((list.entries.clone(), text(&list)), (before, order));
    }

    #[test]
    fn deleting_a_group_keeps_its_values() {
        let mut list = list("1 [A 2 [B 3 ] 4 ] 5");
        let (a, b) = (id(&list, "A"), id(&list, "B"));
        list.dissolve(a);
        assert_eq!(text(&list), "1 2 [B 3 ] 4 5");
        list.dissolve(b);
        assert_eq!(text(&list), "1 2 3 4 5");
        assert!(list.groups.is_empty());
    }

    #[test]
    fn groups_are_sorted_by_name() {
        let mut list =
            list("1 [stats 2 [Weak 3 ] 4 [Armor 5 ] ] 6 [Day10 7 ] [Bag ] 8 [Day2 9 ] [Bag 10 ]");
        let [first, second] = [4, 6].map(|n| list.groups[n].id);
        list.group_mut(second).unwrap().collapsed = true;
        let old = list.entries.clone();
        let places = list.sort_groups();
        // Values stay between the same rows, and each group keeps what is in it.
        let sorted =
            "1 [Bag ] 6 [Bag 10 ] [Day2 9 ] 8 [Day10 7 ] [stats 2 [Armor 5 ] 4 [Weak 3 ] ]";
        assert_eq!(text(&list), sorted);
        for (entry, place) in list.entries.iter().zip(places) {
            assert_eq!(*entry, old[place]);
        }
        // Two with the same name keep their order.
        let bags: Vec<_> = list.groups.iter().filter(|g| g.name == "Bag").collect();
        assert_eq!([bags[0].id, bags[1].id], [first, second]);
        assert!(bags[1].collapsed && !bags[0].collapsed);
        // Again changes nothing, and neither does a list without groups.
        assert!(list.sort_groups().into_iter().eq(0..10));
        assert_eq!(text(&list), sorted);
        assert!(QuickList::default().sort_groups().is_empty());

        let mut names = ["  ", "Z", "a 1b20", " b", "A 1B3", "", "7", "A", "010", "é"];
        names.sort_by_cached_key(|name| by_name(name));
        assert_eq!(
            names,
            ["7", "010", "A", "A 1B3", "a 1b20", " b", "Z", "é", "  ", ""]
        );
        by_name(&"9".repeat(NAME * 2));
    }

    #[test]
    fn names_can_be_the_same() {
        let mut list = list("[Stats 1 ] [Stats 2 ]");
        let [first, second] = [0, 1].map(|n| list.groups[n].id);
        assert_ne!(first, second);
        list.put(Entry(0), Some(second), None).unwrap();
        assert_eq!(text(&list), "[Stats ] [Stats 2 1 ]");
        list.group_mut(first).unwrap().name = "Items".into();
        assert_eq!(text(&list), "[Items ] [Stats 2 1 ]");
        assert_ne!(list.add_group("Stats"), second);
    }

    /// Removing and adding entries leaves the headers where they are.
    #[test]
    fn headers_stay_between_the_same_entries() {
        let mut list = list("1 [A 2 3 ] [Empty ] 4 [B 5 ]");
        for (gone, expected) in [
            (2, "1 [A 3 ] [Empty ] 4 [B 5 ]"),
            (3, "1 [A ] [Empty ] 4 [B 5 ]"),
            (4, "1 [A ] [Empty ] [B 5 ]"),
            (1, "[A ] [Empty ] [B 5 ]"),
            (5, "[A ] [Empty ] [B ]"),
        ] {
            let Entry(index) = entry(&list, gone) else {
                panic!()
            };
            list.remove(index);
            assert_eq!(text(&list), expected);
        }
        list.entries.push(QuickEntry::new(LockKey::Variable(9)));
        assert_eq!(text(&list), "[A ] [Empty ] [B ] 9");
    }

    #[test]
    fn damaged_groups_lose_no_entry() {
        let entry = |id: u32, group: &str| {
            format!(r#"{{"key":{{"variable":{id}}},"label":"{id}","group":{group}}}"#)
        };
        let read = |groups: &str| {
            let entries: Vec<_> = [entry(1, "1"), entry(2, "2"), entry(3, "null")].into();
            let text = format!(
                r#"{{"engine":"","game":"","entries":[{}],"groups":{groups}}}"#,
                entries.join(",")
            );
            let mut list: QuickList = serde_json::from_str(&text).unwrap();
            list.mend();
            assert_eq!(list.entries.len(), 3, "{groups}");
            let again = super::tests::text(&list);
            list.mend();
            assert_eq!(super::tests::text(&list), again, "{groups}");
            again
        };
        for (groups, expected) in [
            // No groups at all, or not a list.
            ("[]", "1 2 3"),
            ("null", "1 2 3"),
            (r#"{"id":1}"#, "1 2 3"),
            // Whole, and out of order.
            (r#"[{"id":1,"name":"A"}]"#, "[A 1 ] 2 3"),
            (
                r#"[{"id":2,"name":"B","parent":1,"at":3},{"id":1,"name":"A","at":3}]"#,
                "3 [A 1 [B 2 ] ]",
            ),
            // One is unreadable, the other has a strange parent.
            (
                r#"[{"name":"no ID"},7,{"id":2,"name":"B","parent":-5,"at":"x"}]"#,
                "[B 2 ] 1 3",
            ),
            (
                r#"[{"id":2,"name":"B","parent":1},{"id":1,"name":"A","parent":77}]"#,
                "[A [B 2 ] 1 ] 3",
            ),
            // In a circle, and in itself.
            (
                r#"[{"id":1,"name":"A","parent":2},{"id":2,"name":"B","parent":1}]"#,
                "[A [B 2 ] 1 ] 3",
            ),
            (r#"[{"id":1,"name":"A","parent":1}]"#, "[A 1 ] 2 3"),
            // Two with the same ID.
            (
                r#"[{"id":1,"name":"A"},{"id":1,"name":"B","at":99},{"id":4294967295,"name":"C","at":99}]"#,
                "[A 1 ] 3 [B 2 ] [C ]",
            ),
        ] {
            assert_eq!(read(groups), expected, "{groups}");
        }
        // Too deep.
        let chain: Vec<_> = (1..=9)
            .map(|id| format!(r#"{{"id":{id},"name":"{id}","parent":{}}}"#, id - 1))
            .collect();
        let mut list: QuickList = serde_json::from_str(&format!(
            r#"{{"engine":"","game":"","entries":[{}],"groups":[{}]}}"#,
            entry(5, "9"),
            chain.join(",")
        ))
        .unwrap();
        list.mend();
        assert!(list.lines().iter().all(|line| line.depth <= DEPTH));
        assert_eq!((list.entries.len(), list.groups.len()), (1, 9));
    }

    /// Whatever is moved where: nothing is lost, doubled or changed.
    #[test]
    fn random_moves_keep_everything() {
        let mut list = list("1 2 [A 3 [B 4 5 ] 6 ] [C ] 7 [D [E 8 ] ] 9");
        // A simple generator, so that a failure can be repeated.
        let mut seed = 1_u32;
        let mut random = |most: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % most
        };
        let mut moved = 0;
        for _ in 0..4_000 {
            let nodes: Vec<_> = list.lines().iter().map(|line| line.node).collect();
            let node = nodes[random(nodes.len())];
            let parent = match nodes[random(nodes.len())] {
                Header(id) => Some(id),
                Entry(_) => None,
            };
            let beside = list.beside(parent);
            let before = beside.get(random(beside.len() + 1)).copied();
            let old = list.entries.clone();
            match list.put(node, parent, before) {
                Some(places) => {
                    moved += 1;
                    for (entry, place) in list.entries.iter().zip(places) {
                        assert_eq!(entry.key, old[place].key);
                    }
                }
                None => assert_eq!(list.entries, old),
            }
            let mut ids: Vec<_> = list.entries.iter().map(|e| e.key.clone()).collect();
            ids.sort_by_key(|key| format!("{key:?}"));
            assert!(ids.into_iter().eq((1..=9).map(LockKey::Variable)));
            assert_eq!(list.groups.len(), 5);
            let whole = list.clone();
            // It is in order already.
            assert!(list.mend().into_iter().eq(0..9));
            assert!(whole.entries == list.entries && whole.groups == list.groups);
            assert!(list.lines().iter().all(|line| line.depth <= DEPTH));
        }
        assert!(moved > 2_000, "{moved}");
    }
}
