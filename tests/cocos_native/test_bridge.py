"""Plays the trainer for the bridge inside player.cpp.

    test_bridge.py COMMAND...    starts the player, here or with adb shell
"""
import json
import socket
import struct
import subprocess
import sys
import time

PORT, TOKEN = 18492, "/" + "7" * 48
WORK = 0x40
GOLD = WORK + 0x1A04
SLOTS = WORK + 0x7F0
FIGHTERS = 0x15E00
FIRST = [0, 111, 161, 200, 259, 302]


class Trainer:
    def __init__(self):
        self.server = socket.socket()
        self.server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.server.bind(("127.0.0.1", PORT))
        self.server.listen()
        self.server.settimeout(15)

    def accept(self):
        self.socket, _ = self.server.accept()
        self.socket.settimeout(0.05)
        self.buffer, self.state, self.errors, self.beats, self.waiting = b"", None, [], 0, 0
        end = time.time() + 10
        while b"\n" not in self.buffer and time.time() < end:
            self._read()
        line, self.buffer = self.buffer.split(b"\n", 1)
        assert line.decode() == TOKEN, line

    def close(self):
        self.socket.close()

    def _read(self):
        try:
            data = self.socket.recv(1 << 20)
        except socket.timeout:
            return
        if not data:
            raise ConnectionError("the game closed the connection")
        self.buffer += data

    def poll(self):
        self._read()
        *lines, self.buffer = self.buffer.split(b"\n")
        for line in lines:
            message = json.loads(line)
            if message["type"] == "snapshot":
                self.state = message["state"]
                self.size = len(line)
            elif message["type"] == "error":
                self.errors.append(message["message"])
            elif message["type"] == "waiting":
                self.waiting += 1
                self.state = None
            else:
                assert message == {"type": "beat"}, message
                self.beats += 1

    def wait(self, test, what, timeout=10):
        end = time.time() + timeout
        while time.time() < end:
            self.poll()
            if test():
                return
        raise AssertionError(f"timeout: {what}; errors {self.errors}, state {json.dumps(self.state)[:600]}")

    def send(self, **command):
        self.socket.sendall(json.dumps(command).encode() + b"\n")

    def idle(self, seconds=0.9):
        end = time.time() + seconds
        while time.time() < end:
            self.poll()

    def refused(self, part, **command):
        self.errors.clear()
        self.send(**command)
        self.wait(lambda: self.errors, f"an error for {command}")
        assert part in self.errors[0], self.errors
        self.errors.clear()


class Player:
    def __init__(self, command):
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
        assert self.process.stdout.readline().strip() == "ready", "the player did not start"

    def do(self, *words):
        self.process.stdin.write(" ".join(map(str, words)) + "\n")
        self.process.stdin.flush()
        return self.process.stdout.readline().strip()

    def bytes(self, offset, size):
        return bytes(map(int, self.do("read", offset, size).split()))

    def ints(self, offset, count=1):
        return struct.unpack(f"<{count}i", self.bytes(offset, 4 * count))

    def set_ints(self, offset, *values):
        assert self.do("write", offset, *struct.pack(f"<{len(values)}i", *values)) == "ok"

    def character(self, i):
        return self.ints(WORK + 0x10 + i * 0x120, 0x48)


def main():
    trainer = Trainer()
    player = Player(sys.argv[1:])
    trainer.accept()
    state = lambda: trainer.state
    actor = lambda i: state()["actors"][str(i)]

    # At the title, nothing is shown and nothing can be changed.
    trainer.wait(lambda: trainer.waiting >= 2, "the title")
    trainer.refused("Load a save", type="gold", value=5)
    assert player.ints(GOLD) == (200,)

    player.do("scene", "10FieldScene")
    trainer.wait(state, "a game")
    assert state()["gold"] == 200 and state()["speed"] == 1
    assert {k: a["name"] for k, a in state()["actors"].items()} == {"1": "Crono", "2": "Marle", "3": "Lucca", "5": "Frog"}
    who = player.character(0)
    crono = actor(1)
    assert (crono["level"], crono["hp"], crono["mp"], crono["exp"]) == (1, 50, 8, 0)
    assert crono["stats"] == [who[8], who[6], *who[9:16]] and crono["stats"][:5] == [70, 8, 5, 5, 10], crono
    assert state()["items"]["1"] == {"name": "Item 1", "value": 0}
    assert state()["items"]["260"] == {"name": "Item 260, which has a long name", "value": 0}
    assert state()["items"]["303"]["read_only"] and "302" not in state()["items"] and "0" not in state()["items"]
    values = {v["name"]: v for v in state()["variables"].values()}
    assert values["Story progress"] == {"name": "Story progress", "value": 7, "read_only": True}
    assert values["Party 3"]["value"] == "Frog" and values["Reserve 1"]["value"] == "Lucca" and values["Reserve 2"]["value"] == "-"
    assert values["Crono: weapon"]["value"] == "Item 1" and values["Crono: accessory"]["value"] == "Item 201"
    print(f"  reads, {trainer.size} bytes")

    trainer.send(type="gold", value=12345)
    trainer.wait(lambda: state()["gold"] == 12345, "gold")
    trainer.send(type="gold", value=99_999_999)
    trainer.wait(lambda: state()["gold"] == 9_999_999, "the most gold")
    trainer.refused("0 to 9999999", type="gold", value=-1)
    trainer.refused("whole number", type="gold", value="many")
    trainer.refused("whole number", type="gold", value=1.5)
    trainer.send(type="actor", id=1, field="hp", value=999)
    trainer.wait(lambda: actor(1)["hp"] == 70, "HP up to the maximum")
    trainer.send(type="actor", id=1, field="mp", value=0)
    trainer.wait(lambda: actor(1)["mp"] == 0, "MP")
    trainer.refused("1 to 70", type="actor", id=1, field="hp", value=0)
    trainer.refused("not in the party", type="actor", id=4, field="hp", value=5)
    trainer.refused("not in the party", type="actor", id=-1, field="hp", value=5)
    trainer.refused("story", type="variable", id=0, value=9)
    trainer.refused("Unknown", type="actor", id=1, field="name", value=9)

    for index, value in enumerate([500, 60, 40, 41, 12, 43, 44, 45, 46]):
        trainer.send(type="stat", id=2, index=index, value=value)
    trainer.wait(lambda: actor(2)["stats"] == [500, 60, 40, 41, 12, 43, 44, 45, 46], "stats")
    assert player.character(1)[4] == 500, "maximum HP with equipment"
    trainer.refused("1 to 999", type="stat", id=2, index=0, value=0)
    trainer.refused("1 to 99", type="stat", id=2, index=4, value=0)
    trainer.send(type="stat", id=5, index=0, value=5000)
    trainer.send(type="stat", id=5, index=8, value=999)
    trainer.wait(lambda: actor(5)["stats"][0] == 999 and actor(5)["stats"][8] == 99, "the highest stats")
    trainer.refused("Unknown", type="stat", id=2, index=9, value=1)

    # Levels come with the EXP and the growth that the game gives for them.
    trainer.send(type="actor", id=1, field="level", value=10)
    trainer.wait(lambda: actor(1)["level"] == 10, "level")
    table = player.character(0)
    assert table[17] > 0 and actor(1)["exp"] == table[17] and table[8] > 70 and table[6] > 8 and table[9] > 5, table
    trainer.refused("only be raised", type="actor", id=1, field="level", value=9)
    trainer.refused("only be raised", type="actor", id=1, field="exp", value=1)
    trainer.refused("At this level", type="stat", id=1, index=2, value=3)
    trainer.send(type="actor", id=1, field="exp", value=table[17] + table[37] - 1)
    trainer.wait(lambda: actor(1)["exp"] == table[17] + table[37] - 1, "EXP")
    assert actor(1)["level"] == 10 and player.character(0)[37] == 1
    trainer.send(type="actor", id=1, field="exp", value=actor(1)["exp"] + 1)
    trainer.wait(lambda: actor(1)["level"] == 11, "EXP for one more level")
    trainer.send(type="actor", id=1, field="level", value=500)
    trainer.wait(lambda: actor(1)["level"] == 99, "the highest level")
    assert max(player.character(0)[9:16]) <= 99
    print("  characters")

    # Potions are 259 + 1, saved as 0x4001 in the first free slot of their kind.
    count = lambda item: state()["items"][str(item)]["value"]
    place = SLOTS + 12 * FIRST[4]
    trainer.send(type="item", id=260, value=7)
    trainer.send(type="item", id=262, value=99)
    trainer.wait(lambda: (count(260), count(262)) == (7, 99), "new items")
    assert player.ints(place, 6) == (0x4001, 7, 0, 0x4003, 99, 0)
    assert player.ints(WORK + 0x65FC + 4 * (260 // 8))[0] & 1 << 260 % 8
    trainer.send(type="item", id=260, value=0)
    trainer.wait(lambda: count(260) == 0, "no items")
    assert player.ints(place, 2) == (0, 0)
    trainer.send(type="item", id=263, value=1)
    trainer.wait(lambda: count(263) == 1, "a slot that became free")
    assert player.ints(place, 5) == (0x4004, 1, 0, 0x4003, 99)
    trainer.refused("0 to 99", type="item", id=260, value=-1)
    trainer.send(type="item", id=1, value=2**32 + 5)
    trainer.wait(lambda: count(1) == 99, "the most items")
    trainer.refused("story", type="item", id=303, value=1)
    for unknown in (0, 111, 347, -5, 2**40):
        trainer.refused("Unknown", type="item", id=unknown, value=1)
    player.do("scene", "9MenuScene")
    trainer.refused("Close the menu", type="item", id=263, value=5)
    player.do("scene", "10WorldScene")
    print("  items")

    # Locks hold in every frame, and wait while a value cannot be changed.
    trainer.send(op="lock", type="actor", id=2, field="hp", value=999)
    trainer.send(op="lock", type="item", id=262, value=50)
    trainer.wait(lambda: actor(2)["hp"] == 500 and count(262) == 50, "locks")
    who = WORK + 0x10 + 0x120
    player.set_ints(who + 0x14, 3)
    time.sleep(0.1)
    assert player.ints(who + 0x14) == (500,)
    trainer.send(op="lock", type="stat", id=2, index=2, value=-5)
    trainer.wait(lambda: trainer.errors, "an impossible lock")
    trainer.idle()
    assert len(trainer.errors) == 1, trainer.errors
    trainer.errors.clear()

    player.do("scene", "10FieldScene")
    player.set_ints(place + 16, 20)
    fighter = lambda k: FIGHTERS + k * 0x80 + 3
    for k in range(3):
        player.do("write", FIGHTERS + k * 0x80, *[0] * 0x80)
    player.do("battle", 1)
    trainer.idle(0.5)
    assert player.bytes(fighter(1), 6) == bytes(6), "a battle that is not set up"
    trainer.refused("just beginning", type="actor", id=2, field="mp", value=1)
    player.do("write", fighter(0), *struct.pack("<HHH", 0, player.character(0)[4], 0))
    player.do("write", fighter(1), *struct.pack("<HHH", 100, 500, 33))
    trainer.wait(lambda: actor(2)["mp"] == 33 and actor(2)["hp"] == 500, "values of the battle")
    assert struct.unpack("<HHH", player.bytes(fighter(1), 6)) == (500, 500, 33)
    trainer.send(type="actor", id=2, field="mp", value=12)
    trainer.wait(lambda: actor(2)["mp"] == 12, "MP in a battle")
    assert player.character(1)[7] == 8, "the saved MP stay until the battle ends"
    trainer.refused("knocked out", type="actor", id=1, field="hp", value=5)
    trainer.refused("after the battle", type="stat", id=2, index=2, value=50)
    trainer.refused("after the battle", type="item", id=262, value=5)
    trainer.send(op="unlock", type="actor", id=2, field="hp", value=999)
    trainer.idle(0.3)
    player.do("write", fighter(1), 100, 0)
    trainer.wait(lambda: actor(2)["hp"] == 100, "unlocked HP")
    player.do("battle", 0)
    trainer.wait(lambda: count(262) == 50, "a lock after the battle")
    assert not trainer.errors, trainer.errors
    print("  locks and battles")

    trainer.send(cmd="set_speed", speed=3)
    trainer.wait(lambda: state()["speed"] == 3, "speed")
    trainer.refused("not possible", cmd="set_speed", speed=50)
    # Android stops the game while another app is open.
    player.do("freeze", 1)
    beats = trainer.beats
    trainer.wait(lambda: trainer.beats >= beats + 2, "beats")
    player.do("freeze", 0)
    beats = trainer.beats
    trainer.idle(2.5)
    assert trainer.beats <= beats + 1, "beats while the game runs"

    trainer.close()
    time.sleep(0.3)
    assert player.do("speed") == "1"
    player.set_ints(place + 16, 20)
    time.sleep(0.2)
    assert player.ints(place + 16) == (20,), "locks end with the connection"
    trainer.accept()
    trainer.wait(state, "the game again")
    assert count(262) == 20 and state()["speed"] == 1
    trainer.socket.sendall(b'nonsense\n{"type":"gold"\n{}\n{"type":"gold","value":77}\n')
    trainer.wait(lambda: state()["gold"] == 77, "gold after nonsense")
    player.do("scene", "10TitleScene")
    trainer.wait(lambda: state() is None, "the title again")
    trainer.close()
    print("  speed, pause and reconnect")
    player.process.stdin.close()
    assert player.process.wait(10) == 0


if __name__ == "__main__":
    main()
