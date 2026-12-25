//! The running game: which objects are the player's, which actors are in the
//! world, and which classes hold a game's progress.
use super::{
    memory::{Memory, Source},
    names::Names,
    objects::{Object, Objects},
    types::Types,
    values::{Game, Owner, Plans, from_engine},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Classes searched by value, in the order of their results. The game's own plain
/// objects, such as managers, come after them and those of `LATE` at the end.
const SEARCHED: [&str; 11] = [
    "GameInstance",
    "Subsystem",
    "UserWidget",
    "AttributeSet",
    "SaveGame",
    "PlayerState",
    "PlayerController",
    "GameStateBase",
    "Pawn",
    "Actor",
    "ActorComponent",
];
const LATE: [&str; 3] = ["DataAsset", "Widget", "AnimInstance"];
/// Types, assets and other content. They hold no progress.
const CONTENT: [&str; 24] = [
    "Field",
    "Package",
    "Texture",
    "MaterialInterface",
    "MaterialExpression",
    "MaterialFunctionInterface",
    "SoundBase",
    "SoundNode",
    "StreamableRenderAsset",
    "StaticMesh",
    "SkeletalMesh",
    "SkinnedAsset",
    "AnimationAsset",
    "AnimNotify",
    "AnimNotifyState",
    "WidgetTree",
    "DataTable",
    "CurveBase",
    "World",
    "Level",
    "BTNode",
    "BlueprintFunctionLibrary",
    "SCS_Node",
    "SimpleConstructionScript",
];
/// How many ranks `Class::rank` has.
pub(super) const RANKS: usize = SEARCHED.len() + 2;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Class {
    /// Not from the engine or one of its plugins.
    pub own: bool,
    pub content: bool,
    pub actor: bool,
    /// Where the results of this class belong. None if it holds no progress.
    pub rank: Option<usize>,
}

/// Everything that is known about a game.
pub(super) struct Runtime {
    pub memory: Memory,
    pub names: Names,
    pub objects: Objects,
    pub types: Types,
    pub plans: Plans,
    classes: HashMap<u64, Class>,
    /// The class that each class is based on.
    parents: HashMap<u64, u64>,
    serials: HashMap<u64, (Object, i64)>,
    serial: i64,
    pub engine: Option<Object>,
    pub instance: Option<Object>,
    pub world: Option<Object>,
    pub levels: Vec<Object>,
    pub settings: Option<Object>,
}

impl Runtime {
    /// Fails while the game is still loading, so this can be tried again.
    pub fn new(source: Box<dyn Source>) -> Result<Self, String> {
        let memory = Memory::new(source)?;
        let mut names = Names::find(&memory).ok_or("The names of this game were not found.")?;
        let mut objects =
            Objects::find(&memory).ok_or("The objects of this game were not found. If Android shows a message above the game, answer it and wait until the game has started.")?;
        objects.refresh(&memory, true);
        names.load(
            &memory,
            objects.iter().map(|o| o.name.0).collect::<Vec<_>>(),
        );
        let types = Types::new(&memory, &mut names, &objects)?;
        let mut runtime = Self {
            memory,
            names,
            objects,
            types,
            plans: Plans::default(),
            classes: HashMap::new(),
            parents: HashMap::new(),
            serials: HashMap::new(),
            serial: 0,
            engine: None,
            instance: None,
            world: None,
            levels: Vec::new(),
            settings: None,
        };
        runtime.load_parents();
        runtime.find_world();
        Ok(runtime)
    }

    /// What reading values needs, apart from the plans.
    pub fn parts(&mut self) -> (&mut Plans, Game<'_>) {
        let game = Game {
            memory: &self.memory,
            names: &mut self.names,
            objects: &self.objects,
            types: &mut self.types,
        };
        (&mut self.plans, game)
    }

    pub fn game(&mut self) -> Game<'_> {
        self.parts().1
    }

    /// Looks at which objects exist now. Returns whether the world is another one.
    pub fn refresh(&mut self, all: bool) -> bool {
        if self.objects.refresh(&self.memory, all) {
            let _ = self.memory.refresh();
            let ids: Vec<_> = self.objects.iter().map(|o| o.name.0).collect();
            self.names.load(&self.memory, ids);
            // A class that was unloaded can leave its place to another one.
            let objects = &self.objects;
            let gone = |class: &u64| objects.get(*class).is_none();
            if self.parents.keys().any(gone) {
                self.types.retain(objects);
                self.plans.clear();
                self.classes.clear();
                self.parents.clear();
            }
            self.load_parents();
            let objects = &self.objects;
            self.serials
                .retain(|at, (object, _)| objects.get(*at).is_some_and(|o| same(o, object)));
        }
        let before = self.world.map(|w| (w.address, w.index, w.name));
        self.find_world();
        before != self.world.map(|w| (w.address, w.index, w.name))
    }

    fn load_parents(&mut self) {
        let known = &self.parents;
        let mut queue: Vec<u64> = self
            .objects
            .iter()
            .map(|o| o.class)
            .collect::<HashSet<_>>()
            .into_iter()
            .filter(|class| !known.contains_key(class))
            .collect();
        while !queue.is_empty() {
            let parents = self.types.parents(&self.memory, &queue);
            let mut next = HashSet::new();
            for (class, parent) in queue.iter().zip(parents) {
                self.parents.insert(*class, parent);
                if parent != 0 && self.objects.get(parent).is_some() {
                    next.insert(parent);
                }
            }
            queue = next
                .into_iter()
                .filter(|c| !self.parents.contains_key(c))
                .collect();
        }
    }

    pub fn name(&self, object: &Object) -> Arc<str> {
        self.names.full(object.name.0, object.name.1)
    }

    pub fn name_at(&self, address: u64) -> Arc<str> {
        self.objects
            .get(address)
            .map_or("".into(), |o| self.name(o))
    }

    /// The names of a class and those it is based on.
    pub fn bases(&self, class: u64) -> impl Iterator<Item = Arc<str>> {
        let mut at = class;
        let mut left = 64;
        std::iter::from_fn(move || {
            let object = self.objects.get(at).filter(|_| left > 0)?;
            (at, left) = (self.parents.get(&at).copied().unwrap_or(0), left - 1);
            Some(self.name(object))
        })
    }

    pub fn is_a(&self, class: u64, name: &str) -> bool {
        self.bases(class)
            .any(|base| base.eq_ignore_ascii_case(name))
    }

    pub fn class(&mut self, class: u64) -> Class {
        if let Some(known) = self.classes.get(&class) {
            return *known;
        }
        let bases: HashSet<Arc<str>> = self.bases(class).collect();
        let has = |name: &&str| bases.contains(*name);
        let own = !from_engine(&super::types::package(&self.objects, &self.names, class));
        let content = CONTENT.iter().any(&has);
        let rank = SEARCHED.iter().position(&has).or(match own && !content {
            true if LATE.iter().any(&has) => Some(SEARCHED.len() + 1),
            true => Some(SEARCHED.len()),
            false => None,
        });
        let known = Class {
            own,
            content,
            actor: has(&"Actor"),
            rank,
        };
        self.classes.insert(class, known);
        known
    }

    /// The objects of a class and of those based on it, without templates.
    pub fn instances(&self, name: &str) -> Vec<Object> {
        let mut fits: HashMap<u64, bool> = HashMap::new();
        self.objects
            .iter()
            .filter(|o| !o.template() && !o.dying())
            .filter(|o| {
                *fits
                    .entry(o.class)
                    .or_insert_with(|| self.is_a(o.class, name))
            })
            .copied()
            .collect()
    }

    pub fn alive(&self, object: &Option<Object>) -> bool {
        object.is_some_and(|o| self.objects.alive(&self.memory, &[o])[0])
    }

    /// Where a property of an object is, and how large it is.
    fn property(&mut self, object: &Object, name: &str) -> Option<(u64, u32)> {
        let Game {
            memory,
            names,
            objects,
            types,
        } = self.game();
        types.load(memory, names, objects, &[object.class]);
        let property = types.property(object.class, name)?;
        Some((object.address + u64::from(property.offset), property.size))
    }

    /// The object that a property refers to.
    pub fn follow(&mut self, object: &Object, name: &str) -> Option<Object> {
        let (at, _) = self.property(object, name)?;
        self.objects.get(self.memory.pointer(at)).copied()
    }

    fn list(&mut self, object: &Object, name: &str) -> Vec<Object> {
        let word = self.memory.pointer_size();
        let Some(head) = self
            .property(object, name)
            .and_then(|(at, _)| self.memory.read(at, word + 8))
        else {
            return Vec::new();
        };
        let head = self.memory.bytes(&head);
        let count = head.u32(word).min(4096) as u64;
        let places: Vec<_> = (0..count)
            .map(|i| head.pointer(0) + i * word as u64)
            .collect();
        let found = self.memory.pointers(&places);
        found
            .iter()
            .filter_map(|at| self.objects.get(*at))
            .copied()
            .collect()
    }

    fn find_world(&mut self) {
        if !self.alive(&self.engine) {
            self.engine = self.instances("GameEngine").first().copied();
        }
        let engine = self.engine;
        let view = engine.and_then(|engine| self.follow(&engine, "GameViewport"));
        let mut world = view.and_then(|view| self.follow(&view, "World"));
        self.instance = view.and_then(|view| self.follow(&view, "GameInstance"));
        if world.is_none() {
            // Without a window there is still a game.
            world = self
                .instances("World")
                .into_iter()
                .find(|world| self.follow(world, "OwningGameInstance").is_some());
        }
        self.world = world;
        self.levels.clear();
        self.settings = None;
        let Some(world) = world else { return };
        if let Some(instance) = self.follow(&world, "OwningGameInstance") {
            self.instance = Some(instance);
        }
        let persistent = self.follow(&world, "PersistentLevel");
        self.levels.extend(persistent);
        for level in self.list(&world, "Levels") {
            if !self
                .levels
                .iter()
                .any(|known| known.address == level.address)
            {
                self.levels.push(level);
            }
        }
        let inside = persistent.map_or(&[][..], |level| self.objects.inside(level.address));
        let objects = inside.iter().filter_map(|at| self.objects.get(*at));
        let mut settings = objects.filter(|o| !o.dying() && self.is_a(o.class, "WorldSettings"));
        self.settings = settings.next().copied();
    }

    /// The controller of the one who plays here.
    fn controller(&mut self) -> Option<Object> {
        let instance = self.instance?;
        let players = self.list(&instance, "LocalPlayers");
        let own = players
            .first()
            .and_then(|player| self.follow(player, "PlayerController"));
        own.or_else(|| self.instances("PlayerController").first().copied())
    }

    /// The objects which usually hold a game's state.
    pub fn globals(&mut self) -> Vec<Object> {
        let mut list: Vec<Object> = Vec::new();
        let add = |list: &mut Vec<Object>, object: Option<Object>| {
            if let Some(object) = object
                && !list.iter().any(|known| known.address == object.address)
            {
                list.push(object);
            }
        };
        add(&mut list, self.instance);
        if let Some(world) = self.world {
            for name in ["GameState", "AuthorityGameMode"] {
                let object = self.follow(&world, name);
                add(&mut list, object);
            }
        }
        if let Some(controller) = self.controller() {
            let state = self.follow(&controller, "PlayerState");
            let pawn = self.follow(&controller, "Pawn");
            for object in [state, Some(controller), pawn] {
                add(&mut list, object);
            }
        }
        // The engine's own subsystems hold no state of the game.
        for class in [
            "GameInstanceSubsystem",
            "LocalPlayerSubsystem",
            "WorldSubsystem",
        ] {
            for object in self.instances(class) {
                if self.class(object.class).own {
                    add(&mut list, Some(object));
                }
            }
        }
        // Many games keep their state in managers and components of these objects.
        let mut first = 0;
        for _ in 0..2 {
            let now = list[first..].to_vec();
            first = list.len();
            let (plans, mut game) = self.parts();
            let links = plans.links(&mut game, &now);
            for at in links.into_iter().flatten() {
                let Some(object) = self.objects.get(at).copied() else {
                    continue;
                };
                let class = self.class(object.class);
                if class.own && !class.content && !class.actor && !object.template() {
                    add(&mut list, Some(object));
                }
            }
        }
        list
    }

    /// The same number for the same object, so that rows keep their IDs.
    pub fn number(&mut self, object: &Object) -> i64 {
        let known = self.serials.get(&object.address);
        if let Some((_, number)) = known.filter(|(known, _)| same(known, object)) {
            return *number;
        }
        self.serial += 1;
        self.serials.insert(object.address, (*object, self.serial));
        self.serial
    }

    pub fn numbered(&self, number: i64) -> Option<Object> {
        let mut all = self.serials.values();
        all.find(|(_, known)| *known == number)
            .map(|(object, _)| *object)
    }

    pub fn owner(&mut self, object: &Object) -> Arc<Owner> {
        Arc::new(Owner {
            object: *object,
            name: self.name(object),
            class: self.name_at(object.class),
            number: self.number(object),
        })
    }

    /// The actors of a level. The list which a level has of them cannot be found
    /// by name, but they all belong to it.
    pub fn actors(&self, level: &Object) -> Vec<Object> {
        self.belonging(level, "Actor")
    }

    pub fn components(&self, actor: &Object) -> Vec<Object> {
        self.belonging(actor, "ActorComponent")
    }

    fn belonging(&self, to: &Object, class: &str) -> Vec<Object> {
        let mut fits: HashMap<u64, bool> = HashMap::new();
        let inside = self.objects.inside(to.address).iter();
        inside
            .filter_map(|at| self.objects.get(*at))
            .filter(|o| !o.dying())
            .filter(|o| {
                *fits
                    .entry(o.class)
                    .or_insert_with(|| self.is_a(o.class, class))
            })
            .copied()
            .collect()
    }

    /// The name of the map a level comes from.
    pub fn level_name(&self, level: &Object) -> String {
        let package = super::types::package(&self.objects, &self.names, level.address);
        package.rsplit('/').next().unwrap_or_default().to_owned()
    }

    /// The factor for the time of the world: its place and value.
    pub fn dilation(&mut self) -> Option<(Object, u64, f32)> {
        let settings = self.settings?;
        let (at, size) = self.property(&settings, "TimeDilation")?;
        let data = self.memory.read(at, 4).filter(|_| size == 4)?;
        Some((
            settings,
            at,
            f32::from_bits(self.memory.bytes(&data).u32(0)),
        ))
    }
}

pub(super) fn same(a: &Object, b: &Object) -> bool {
    (a.address, a.index, a.class, a.name) == (b.address, b.index, b.class, b.name)
}
