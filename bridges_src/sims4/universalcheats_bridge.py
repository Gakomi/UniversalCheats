"""The bridge inside The Sims 4, whose own Python 3.7 loads it as a script mod.

Lists, searches, edits and locks values of the household that is being played.
It exchanges the messages of src/bridges/mailbox.rs with the trainer and does
nothing without a session. All of it runs on the game's simulation thread.
"""
import functools
import json
import math
import os
import re
import time

# Rows of a search, of which there can be more, and of the inspector.
SHOWN = 500
LISTED = 4096
NO_HOUSEHOLD = 'Load a household to see your Sims.'
LIMITS = {'Int': 2 ** 31 - 1, 'Long': 2 ** 63 - 1}


class Field:
    """A value with a name. `read` and `write` ask the game."""

    def __init__(self, owner, name, kind, read, write=None, main=False, near=0.0):
        self.owner = owner
        self.name = name
        self.kind = kind
        self.read = read
        self.write = write
        # Shown on the first page.
        self.main = main
        # A locked need moves all the time. Smaller changes are left alone.
        self.near = near

    @property
    def id(self):
        return self.owner + '.' + self.name


def text_of(value):
    if isinstance(value, bool):
        return 'true' if value else 'false'
    if isinstance(value, float):
        value = round(value, 3)
        return str(int(value)) if value == int(value) else str(value)
    return str(value)


def parse(kind, text):
    """Only text which this type can hold. None otherwise."""
    text = text.strip()
    try:
        if kind == 'Bool':
            return {'true': True, 'false': False}.get(text.lower())
        if kind == 'Float':
            value = float(text)
            return value if math.isfinite(value) else None
        value = int(text)
        return value if abs(value) <= LIMITS[kind] else None
    except ValueError:
        return None


def goal_of(kind, text):
    """A function of the value now and the value before."""
    compare = {
        'changed': lambda now, last: now != last,
        'unchanged': lambda now, last: now == last,
        'increased': lambda now, last: now > last,
        'decreased': lambda now, last: now < last,
    }.get(kind)
    if compare:
        return compare
    if not text.strip():
        return lambda now, last: True
    number = parse('Float', text)
    if number is None:
        return None
    # 100 finds 99.6 and 25.5 finds 25.52, as games round what they show.
    near = 0.5 * 0.1 ** len(text.strip().partition('.')[2])

    def meets(now, _):
        if isinstance(now, bool):
            return False
        return abs(now - number) <= near if isinstance(now, float) else now == number

    return meets


class Bridge:
    """Knows nothing about the game. `world()` returns its fields or raises
    LookupError with the reason why there are none."""

    def __init__(self, world):
        self.world = world
        self.fields = {}
        self.view = 'global'
        self.filter = ''
        self.tracks = {}
        # (action, id) to the text, its type and what the game made of it.
        self.locks = {}
        self.found = []
        self.undo = None
        self.missing = ''
        self.message = ''

    def refresh(self):
        try:
            fields = {}
            for field in self.world():
                fields.setdefault(field.id, field)
            self.fields = fields
            self.missing = ''
        except LookupError as reason:
            self.fields = {}
            self.missing = str(reason.args[0])
        except Exception as error:
            self.fields = {}
            self.missing = 'This version of the game cannot be read: %r' % (error,)

    @staticmethod
    def value(field):
        try:
            value = field.read()
        except Exception:
            return None
        if isinstance(value, float) and not math.isfinite(value):
            return None
        return value

    def hold(self):
        """Puts locked values back."""
        for (_, name), lock in self.locks.items():
            field = self.fields.get(name)
            if field is None or field.write is None or field.kind != lock['kind']:
                continue
            goal, now = parse(field.kind, lock['text']), self.value(field)
            if goal is None or now is None or abs(now - goal) <= field.near:
                continue
            stored = lock['stored']
            if stored is not None and abs(now - stored) <= field.near:
                continue
            try:
                field.write(goal)
            except Exception as error:
                self.message = '%s: %s' % (field.name, error)
            # In case the game limits it, or refuses.
            lock['stored'] = self.value(field)

    def command(self, line):
        try:
            command = json.loads(line)
        except ValueError:
            return
        if not isinstance(command, dict) or command.get('type') != 'unity':
            return
        action, name, kind, value = (
            str(command.get(key) or '') for key in ('action', 'id', 'kind', 'value'))
        if action == 'view':
            self.view = name
        elif action == 'track':
            self.tracks[name] = True
        elif action == 'untrack':
            self.tracks.pop(name, None)
        elif command.get('op') == 'lock':
            self.locks[action, name] = {'kind': kind, 'text': value, 'stored': None}
        elif command.get('op'):
            self.locks.pop((action, name), None)
        else:
            self.message = ''
            self.act(action, name, kind, value)

    def act(self, action, name, kind, value):
        if action == 'scan':
            return
        if action == 'class':
            self.filter = name.strip().lower()
        elif action in ('find', 'filter'):
            first = action == 'find'
            goal = goal_of('' if first else kind, value)
            if goal is None:
                self.message = 'Enter a number.'
                return
            old = self.found
            self.found = self.search(goal, None if first else old)
            self.undo = None if first else old
        elif action == 'back':
            if self.undo is not None:
                self.found, self.undo = self.undo, None
        elif action == 'clear':
            self.found, self.undo = [], None
        elif action == 'scale':
            self.message = 'The speed of this game cannot be changed.'
        else:
            self.message = self.edit(name, value)

    def search(self, goal, last):
        if last is None:
            last = [(name, None) for name in self.fields]
        found = []
        for name, before in last:
            field = self.fields.get(name)
            now = self.value(field) if field else None
            if now is not None and goal(now, before):
                found.append((name, now))
        return found

    def edit(self, name, text):
        """What went wrong, if anything did."""
        field = self.fields.get(name)
        if field is None:
            return self.missing or 'This value is not there right now.'
        if field.write is None:
            return '%s is read-only.' % field.name
        goal = parse(field.kind, text)
        if goal is None:
            return '%s cannot hold %s.' % (field.name, text)
        try:
            field.write(goal)
        except Exception as error:
            return '%s: %s' % (field.name, error)
        now = self.value(field)
        if now is None or abs(now - goal) <= max(field.near, 0.001):
            return ''
        return 'The game set %s to %s.' % (field.name, text_of(now))

    def snapshot(self):
        rows = []
        seen = set()

        def add(group, name, last=None):
            field = self.fields.get(name)
            value = self.value(field) if field else None
            if value is None or (group, name) in seen:
                return
            seen.add((group, name))
            rows.append({
                'id': name, 'group': group, 'owner': field.owner,
                'className': field.owner, 'instance': 0, 'name': field.name,
                'kind': field.kind, 'value': text_of(value),
                'previous': None if last is None else text_of(last)})

        # Pinned and locked values are sent whichever page is open.
        for name in self.tracks:
            add('path', name)
        for action, name in self.locks:
            add(action, name)
        if self.view in ('', 'global'):
            for name, field in self.fields.items():
                if field.main:
                    add('global', name)
        elif self.view == 'field':
            wanted = [n for n in self.fields if self.filter in n.lower()]
            for name in wanted[:LISTED]:
                add('field', name)
        elif self.view == 'match':
            for name, last in self.found[:SHOWN]:
                add('match', name, last)
        return json.dumps({'type': 'unity', 'unity': {
            'speed_available': False, 'scale': 1.0, 'matches': len(self.found),
            'can_back': self.undo is not None, 'searching': False,
            'message': self.message or self.missing, 'rows': rows}})


class Mailbox:
    """The game's side of the files in src/bridges/mailbox.rs."""

    def __init__(self, folder):
        self.folder = folder

    def path(self, name):
        return os.path.join(self.folder, name)

    def token(self):
        try:
            with open(self.path('session'), encoding='utf-8') as file:
                token = file.read(64)
        except (OSError, ValueError):
            return None
        return token if re.match('/[0-9a-f]{48}$', token) else None

    def receive(self, token):
        path = self.path('trainer.msg')
        if not os.path.exists(path):
            return []
        try:
            with open(path, encoding='utf-8') as file:
                lines = file.read().split('\n')
            # Otherwise it would be read again.
            os.remove(path)
        except (OSError, ValueError):
            return []
        return [line for line in lines[1:] if line] if lines[0] == token else []

    def free(self):
        """Whether the last message was read."""
        return not os.path.exists(self.path('game.msg'))

    def send(self, token, message):
        staged = self.path('game.tmp')
        try:
            with open(staged, 'w', encoding='utf-8', newline='\n') as file:
                file.write(token + '\n' + message + '\n')
            os.replace(staged, self.path('game.msg'))
        except OSError:
            pass


class Host:
    """Called on every tick of the game."""

    def __init__(self, mailbox, world, clock=time.monotonic):
        self.mailbox = mailbox
        self.world = world
        self.clock = clock
        self.token = None
        self.bridge = None
        self.next_look = self.next_poll = self.next_step = 0.0

    def tick(self):
        now = self.clock()
        if now >= self.next_look:
            self.next_look = now + 1.0
            token = self.mailbox.token()
            if token != self.token:
                self.token = token
                self.bridge = Bridge(self.world) if token else None
        if self.bridge is None or now < self.next_poll:
            return
        self.next_poll = now + 0.05
        commands = self.mailbox.receive(self.token)
        if not commands and now < self.next_step:
            return
        self.next_step = now + 0.25
        self.bridge.refresh()
        for line in commands:
            self.bridge.command(line)
        self.bridge.hold()
        if self.mailbox.free():
            self.mailbox.send(self.token, self.bridge.snapshot())


PREFIX = re.compile(
    '^(statistic|commodity|motive|career|rankedstatistic|ranked)_+(skill_+)?'
    '((adult|child|toddler|teen|kids)?(major|minor)?_+)?', re.I)


@functools.lru_cache(maxsize=None)
def readable(name):
    """statistic_Skill_AdultMajor_HomestyleCooking is Homestyle Cooking."""
    short = PREFIX.sub('', name) or name
    short = re.sub('(?<=[a-z0-9])(?=[A-Z])', ' ', short.replace('_', ' '))
    return ' '.join(word[0].upper() + word[1:] for word in short.split())


def own_name(thing):
    kind = thing if isinstance(thing, type) else type(thing)
    return kind.__name__


def unique(fields):
    """Different values of the game can get the same readable name."""
    seen = {}
    for field, raw in fields:
        if field.id in seen:
            field.name = '%s (%s)' % (field.name, raw)
        seen[field.id] = True
        yield field


def funds_field(household):
    funds = household.funds

    def write(value):
        from protocolbuffers import Consts_pb2
        reason = Consts_pb2.TELEMETRY_MONEY_CHEAT
        change = max(value, 0) - int(funds.money)
        if change > 0:
            funds.add(change, reason)
        elif change < 0:
            funds.try_remove(-change, reason)

    return Field('Household', 'Simoleons', 'Int', lambda: int(funds.money), write, True)


def satisfaction_field(owner, sim):
    def write(value):
        from protocolbuffers import DistributorOps_pb2
        # Not as a difference, which the game multiplies for some Sims.
        sim._satisfaction_tracker.set_satisfaction_points(
            max(value, 0), DistributorOps_pb2.SetWhimBucks.COMMAND)

    return Field(owner, 'Satisfaction Points', 'Int',
                 lambda: int(sim.get_satisfaction_points()), write, True)


def skill_field(owner, skill):
    def write(value):
        levels = skill.get_level_list()
        highest = len(levels) if levels else value
        level = min(max(value, 1), highest)
        # The game starts the level again, which would lose its progress.
        if level != skill.get_user_value():
            skill.set_user_value(level)

    shown = not getattr(skill, 'hidden', False)
    return Field(owner, readable(own_name(skill)) + ' Level', 'Int',
                 lambda: int(skill.get_user_value()), write, shown)


def points_field(owner, stat, name, main):
    def write(value):
        stat.set_value(min(max(value, stat.min_value), stat.max_value))

    return Field(owner, name, 'Float', lambda: float(stat.get_value()), write, main, 0.5)


def career_fields(owner, career):
    name = readable(own_name(career))

    def level(value):
        change = value - int(career.user_level)
        if change > 0:
            if not career.can_change_level():
                raise ValueError('this job cannot go higher.')
            # Beyond the end of its track the game asks for a branch.
            left = len(career.current_track_tuning.career_levels) - 1 - career.level
            career.promote(min(change, max(left, 1)))
        elif change < 0:
            # The game fires a Sim instead if the job goes badly.
            lowest = career.current_level_tuning.fired_performance_level
            if career.work_performance <= lowest:
                raise ValueError('raise the performance first, or the Sim is fired.')
            change = min(-change, career.level)
            if not change:
                raise ValueError('this is the lowest level of this job.')
            career.demote(change)

    def performance(value):
        tracker = career.sim_info.statistic_tracker
        stat = career.current_level_tuning.performance_stat
        value = min(max(value, stat.min_value), stat.max_value)
        tracker.set_value(stat, value, add=True)

    yield Field(owner, name + ' Job Level', 'Int', lambda: int(career.user_level), level, True)
    yield Field(owner, name + ' Job Performance', 'Float',
                lambda: float(career.work_performance), performance, True, 0.5)


def sim_fields(owner, sim):
    if sim._satisfaction_tracker is not None:
        yield satisfaction_field(owner, sim), 'satisfaction'
    for career in list(sim.careers.values()):
        for field in career_fields(owner, career):
            yield field, own_name(career)
    needs, skills, rest = [], [], []
    for tracker in (sim.commodity_tracker, sim.statistic_tracker):
        for stat in list(tracker) if tracker is not None else ():
            raw = own_name(stat)
            if stat.is_skill:
                skills.append((skill_field(owner, stat), raw))
                rest.append((points_field(owner, stat, readable(raw) + ' Points', False), raw))
            elif raw.lower().startswith('motive_') and getattr(stat, 'visible', False):
                needs.append((points_field(owner, stat, readable(raw), True), raw))
            else:
                rest.append((points_field(owner, stat, readable(raw), False), raw))
    for group in (needs, skills, rest):
        group.sort(key=lambda pair: pair[0].name)
        for pair in group:
            yield pair


def household_fields():
    import services
    zone = services.current_zone()
    if zone is None or not zone.is_zone_running:
        raise LookupError(NO_HOUSEHOLD)
    household = services.active_household()
    if household is None:
        raise LookupError(NO_HOUSEHOLD)
    fields = [funds_field(household)]
    owners = {'Household'}
    for sim in household.sim_infos:
        # A dot would look like the end of the name.
        name = ('%s %s' % (sim.first_name, sim.last_name)).replace('.', '').strip() or 'Sim'
        owner, count = name, 1
        while owner in owners:
            count += 1
            owner = '%s %d' % (name, count)
        owners.add(owner)
        fields.extend(unique(sim_fields(owner, sim)))
    return fields


def start():
    import clock
    # <user folder>/Mods/UniversalCheats.ts4script/universalcheats_bridge.py
    folder = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    host = Host(Mailbox(os.path.join(folder, 'UniversalCheats', 'ipc')), household_fields)
    original = clock.ServerClock.tick_server_clock

    def tick_server_clock(self, *args, **kwargs):
        result = original(self, *args, **kwargs)
        try:
            host.tick()
        except Exception:
            # The game must go on, whatever happens here.
            pass
        return result

    clock.ServerClock.tick_server_clock = tick_server_clock


if __name__ != '__main__' and '.ts4script' in __file__:
    start()
