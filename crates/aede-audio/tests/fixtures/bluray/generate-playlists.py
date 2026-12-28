#!/usr/bin/env python3
"""Write the synthetic playlists used by catalogue tests.

They declare programmes of about a minute, the shortest admitted length, over
clips holding a tenth of a second: only the opening chapters can be decoded.
"""
import struct
from pathlib import Path

ORIGIN = 63_000  # First presentation time in the clips, at 45 kHz.


def block(data):
    return bytes([len(data)]) + data


def playlist(clip, seconds, marks):
    stream = block(struct.pack(">BH6x", 1, 0x1100)) + block(b"\x80\x31eng")
    table = bytes([0, 0, 0, 0, 0, 1]) + bytes(10) + stream
    times = struct.pack(">II", ORIGIN, ORIGIN + seconds * 45_000)
    item = clip + b"M2TS\0\x01\0" + times + bytes(12) + table
    items = struct.pack(">6xHH", 1, 0) + struct.pack(">H", len(item)) + item
    entries = b"".join(struct.pack(">BBHIHI", 0, 1, 0, ORIGIN + at, 0xFFFF, 0) for at in marks)
    head = b"MPLS0200" + struct.pack(">II", 40, 40 + len(items)) + bytes(24)
    return head + items + struct.pack(">4xH", len(marks)) + entries


here = Path(__file__).parent
(here / "album.mpls").write_bytes(playlist(b"00001", 60, [0, 1_125, 3_375]))
(here / "extra.mpls").write_bytes(playlist(b"00002", 61, [0]))
(here / "menu.mpls").write_bytes(playlist(b"00001", 10, [0]))
