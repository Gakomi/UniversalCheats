"""Tests of the bridge with stand-ins for the parts of the game it uses."""
import json
import os
import sys
import tempfile
import types
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import universalcheats_bridge as uc


class Stat:
    is_skill = False
    min_value, max_value = -100, 100

    def __init__(self, value):
        self.value = value

    def get_value(self):
        return self.value

    def set_value(self, value):
        self.value = value


class motive_Hunger(Stat):
    visible = True


class commodity_BeingHungry(Stat):
    pass


class statistic_Skill_AdultMajor_HomestyleCooking(Stat):
    is_skill = True
    min_value, max_value = 0, 60
    levels = (0, 10, 20, 30)

    def get_level_list(self):
        return self.levels

    def get_user_value(self):
        return sum(self.value >= sum(self.levels[:i + 1]) for i in range(len(self.levels)))

    def set_user_value(self, level):
        self.set_value(sum(self.levels[:level]))


class career_Adult_Writer:
    level, user_level, work_performance = 1, 2, 0.0
    current_track_tuning = types.SimpleNamespace(career_levels=[1, 2, 3, 4])
    current_level_tuning = types.SimpleNamespace(
        fired_performance_level=-90, performance_stat=Stat(0))

    def __init__(self):
        self.sim_info = types.SimpleNamespace(statistic_tracker=self)

    def set_value(self, _stat, value, add):
        self.work_performance = value

    def can_change_level(self):
        return self.level < 3

    def promote(self, count):
        self.level += count
        self.user_level += count

    def demote(self, count):
        self.promote(-count)


class Satisfaction:
    points = 500

    def set_satisfaction_points(self, value, reason):
        assert reason == 7
        self.points = value


class Sim:
    first_name, last_name = 'Bella', 'Goth Jr.'

    def __init__(self):
        self._satisfaction_tracker = Satisfaction()
        self.careers = {1: career_Adult_Writer()}
        self.commodity_tracker = [motive_Hunger(20.0), commodity_BeingHungry(1.0)]
        self.statistic_tracker = [statistic_Skill_AdultMajor_HomestyleCooking(12.0)]

    def get_satisfaction_points(self):
        return self._satisfaction_tracker.points


class Funds:
    money = 20000

    def add(self, amount, reason):
        assert amount > 0 and reason == 5
        self.money = min(self.money + amount, 9999999)

    def try_remove(self, amount, reason):
        assert amount > 0
        self.money -= amount


class Game(unittest.TestCase):
    def setUp(self):
        self.household = types.SimpleNamespace(funds=Funds(), sim_infos=[Sim(), Sim()])
        self.zone = types.SimpleNamespace(is_zone_running=True)
        services = types.ModuleType('services')
        services.current_zone = lambda: self.zone
        services.active_household = lambda: self.household
        protocols = types.ModuleType('protocolbuffers')
        protocols.Consts_pb2 = types.SimpleNamespace(TELEMETRY_MONEY_CHEAT=5)
        protocols.DistributorOps_pb2 = types.SimpleNamespace(
            SetWhimBucks=types.SimpleNamespace(COMMAND=7))
        sys.modules.update(services=services, protocolbuffers=protocols)
        self.bridge = uc.Bridge(uc.household_fields)
        self.bridge.refresh()

    def send(self, action, name='', value='', kind='', op=None):
        command = {'type': 'unity', 'action': action, 'id': name, 'value': value, 'kind': kind}
        if op:
            command['op'] = op
        self.bridge.command(json.dumps(command))
        self.bridge.hold()

    def rows(self, group):
        state = json.loads(self.bridge.snapshot())['unity']
        self.message = state['message']
        return {r['id']: r['value'] for r in state['rows'] if r['group'] == group}

    def test_the_first_page_has_what_players_know(self):
        rows = self.rows('global')
        self.assertEqual(rows['Household.Simoleons'], '20000')
        first = {k[len('Bella Goth Jr.'):]: v for k, v in rows.items()
                 if k.startswith('Bella Goth Jr.')}
        self.assertEqual(first, {
            'Satisfaction Points': '500', 'Writer Job Level': '2',
            'Writer Job Performance': '0', 'Hunger': '20',
            'Homestyle Cooking Level': '2'})
        # Two Sims of the same name stay apart.
        self.assertIn('Bella Goth Jr 2.Hunger', rows)

    def test_edits_use_the_rules_of_the_game(self):
        for name, value, now in [
                ('Household.Simoleons', '5', '5'),
                ('Household.Simoleons', '99999999', '9999999'),
                ('Bella Goth Jr.Satisfaction Points', '9000', '9000'),
                ('Bella Goth Jr.Homestyle Cooking Level', '99', '4'),
                ('Bella Goth Jr.Homestyle Cooking Level', '1', '1'),
                ('Bella Goth Jr.Hunger', '500', '100'),
                ('Bella Goth Jr.Writer Job Level', '4', '4'),
                ('Bella Goth Jr.Writer Job Level', '1', '1'),
                ('Bella Goth Jr.Writer Job Performance', '55', '55')]:
            self.send('global', name, value)
            self.assertEqual(self.rows('global')[name], now, name)
        self.send('global', 'Household.Simoleons', 'many')
        self.rows('global')
        self.assertIn('cannot hold', self.message)

    def test_the_same_level_keeps_its_progress(self):
        self.send('global', 'Bella Goth Jr.Homestyle Cooking Level', '2')
        self.assertEqual(self.household.sim_infos[0].statistic_tracker[0].value, 12)

    def test_a_bad_job_is_not_lost(self):
        job = self.household.sim_infos[0].careers[1]
        job.work_performance = -95
        self.send('global', 'Bella Goth Jr.Writer Job Level', '1')
        self.rows('global')
        self.assertIn('fired', self.message)
        self.assertEqual(job.user_level, 2)

    def test_locks_hold_until_released(self):
        hunger = self.household.sim_infos[0].commodity_tracker[0]
        name = 'Bella Goth Jr.Hunger'
        self.send('path', name, '80', 'Float', 'lock')
        self.assertEqual(hunger.value, 80)
        hunger.value = 30
        self.bridge.hold()
        self.assertEqual((hunger.value, self.rows('path')), (80, {name: '80'}))
        self.send('path', name, op='unlock')
        hunger.value = 30
        self.bridge.hold()
        self.assertEqual(hunger.value, 30)

    def test_a_limited_lock_is_not_written_again(self):
        self.send('path', 'Household.Simoleons', '99999999', 'Int', 'lock')
        self.household.funds.add = None
        self.bridge.hold()
        self.assertEqual(self.bridge.message, '')

    def test_search(self):
        self.send('view', 'match')
        self.send('find', value='20000')
        self.assertEqual(self.rows('match'), {'Household.Simoleons': '20000'})
        self.household.funds.money = 19000
        self.send('filter', kind='decreased')
        self.assertEqual(self.rows('match'), {'Household.Simoleons': '19000'})
        self.send('filter', value='3')
        self.assertEqual(self.rows('match'), {})
        self.send('back')
        self.assertEqual(len(self.rows('match')), 1)
        self.send('view', 'field')
        self.send('class', 'being')
        self.assertEqual(len(self.rows('field')), 2)

    def test_without_a_household(self):
        self.zone.is_zone_running = False
        self.bridge.refresh()
        self.assertEqual((self.rows('global'), self.message), ({}, uc.NO_HOUSEHOLD))
        self.send('global', 'Household.Simoleons', '1')
        self.rows('global')
        self.assertEqual(self.message, uc.NO_HOUSEHOLD)

    def test_messages_go_through_the_files(self):
        with tempfile.TemporaryDirectory() as folder:
            def put(name, text):
                with open(os.path.join(folder, name), 'w', encoding='utf-8') as file:
                    file.write(text)

            now, token = [0.0], '/' + 'a' * 48
            host = uc.Host(uc.Mailbox(folder), uc.household_fields, lambda: now[0])
            host.tick()
            self.assertEqual(os.listdir(folder), [])
            put('session', token)
            put('trainer.msg', '/other\n{}\n')
            now[0] = 2.0
            host.tick()
            self.assertFalse(os.path.exists(os.path.join(folder, 'trainer.msg')))
            with open(os.path.join(folder, 'game.msg'), encoding='utf-8') as file:
                sender, message, _ = file.read().split('\n')
            self.assertEqual((sender, json.loads(message)['type']), (token, 'unity'))
            edit = {'type': 'unity', 'action': 'global', 'id': 'Household.Simoleons',
                    'kind': 'Int', 'value': '7'}
            put('trainer.msg', token + '\n' + json.dumps(edit) + '\n')
            now[0] = 2.1
            host.tick()
            self.assertEqual(self.household.funds.money, 7)
            os.remove(os.path.join(folder, 'session'))
            now[0] = 4.0
            host.tick()
            self.assertIsNone(host.bridge)


if __name__ == '__main__':
    unittest.main()
