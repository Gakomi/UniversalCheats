"""Nobody without the token reaches the memory of a game."""
import hashlib
import json
import struct
import subprocess
import sys

from test_bridge import TOKEN, Trainer

RANDOM = "5" * 32


def proof(who, text):
    return hashlib.sha256(f"{who} {TOKEN}{text}".encode()).hexdigest()


class Memory(Trainer):
    def accept(self):
        self.socket, _ = self.server.accept()
        self.socket.settimeout(8)
        self.file = self.socket.makefile("rb")
        name, version, self.random = self.file.readline().decode().split()
        assert (name, version, len(self.random)) == ("universalcheats-memory", "1", 32)

    def prove(self, text):
        self.socket.sendall(text.encode())
        return self.file.readline().decode()

    def read(self, *parts):
        self.socket.sendall(b"r" + struct.pack("<I", len(parts)) + b"".join(struct.pack("<QI", *part) for part in parts))
        out = []
        for _ in parts:
            (size,) = struct.unpack("<I", self.file.read(4))
            out.append(self.file.read(size))
        return out


trainer = Memory()
player = subprocess.Popen(sys.argv[1:], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL)
try:
    seen = set()
    for wrong in [
        "\n",
        TOKEN + "\n",
        RANDOM + " " + "0" * 64 + "\n",
        # Made for another connection.
        RANDOM + " " + proof("trainer", "6" * 32 + RANDOM) + "\n",
        "x" * 5000,
    ]:
        trainer.accept()
        seen.add(trainer.random)
        try:
            assert trainer.prove(wrong) == "", wrong
        except ConnectionResetError:
            pass
        trainer.close()
    trainer.accept()
    assert len(seen | {trainer.random}) == 6, "every connection has its own text"
    both = trainer.random + RANDOM
    answer = trainer.prove(f"{RANDOM} {proof('trainer', both)}\n")
    assert answer[:64] == proof("game", both)
    about = json.loads(answer[64:])
    assert about["wide"] and about["begin"] < about["end"], about

    # Memory that does not exist is an answer of no length, not a crash.
    begin = about["begin"]
    assert [len(part) for part in trainer.read((begin, 4), (8, 4), (2**64 - 8, 64), (begin, 0x40))] == [4, 0, 0, 0x40]
    assert trainer.read((begin, 4)) == [b"\x7fELF"]
    trainer.socket.sendall(b"w" + struct.pack("<QI", 8, 4) + b"abcd")
    assert trainer.file.read(1) == b"\0"
    trainer.socket.sendall(b"m")
    (size,) = struct.unpack("<I", trainer.file.read(4))
    assert b"libuniversalcheats_main.so" in trainer.file.read(size)
    # Nothing that it does not understand.
    trainer.socket.sendall(b"w" + struct.pack("<QI", begin, 65) + b"a" * 65)
    try:
        assert trainer.file.read(1) == b""
    except ConnectionResetError:
        pass
    trainer.accept()
    assert player.poll() is None
finally:
    player.kill()
print("ok")
