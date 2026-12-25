#!/usr/bin/python3
"""Hlásí aplikaci, jak je server vytížený a zda ji zpomaluje. O jiných uživatelích nic.

Odpověď: {"load": 0-100, "slowed": true/false, "limited": true/false}. `load` je průměr za
posledních 10 sekund, vyšší z vytížení procesoru a linky. `slowed` znamená vyčerpaný měsíční
strop dat, `limited` denní limit adresy, která se ptá. Ten zjišťuje relay-limited.py.
"""
import asyncio
import json
import os
import time

PORT = 8080
# Podle tarifu serveru. Bez údaje od poskytovatele jde o odhad.
LINK_MBIT = int(os.environ.get("LINK_MBIT", "200"))
INTERVAL = 10
SLOWED = "/run/relay-slowed"
LIMITED = "/run/relay-limited/addresses"


def card():
    with open("/proc/net/route") as routes:
        return next(line.split()[0] for line in list(routes)[1:] if line.split()[1] == "00000000")


def addresses():
    try:
        with open(LIMITED) as file:
            return set(file.read().split())
    except OSError:
        return set()


def measure(name):
    with open("/proc/stat") as stat:
        cpu = [int(value) for value in stat.readline().split()[1:9]]
    traffic = []
    for direction in ("rx", "tx"):
        with open(f"/sys/class/net/{name}/statistics/{direction}_bytes") as counter:
            traffic.append(int(counter.read()))
    # Sloupce 3 a 4 jsou nečinnost a čekání na disk.
    return time.monotonic(), sum(cpu), sum(cpu) - cpu[3] - cpu[4], traffic


def load(old, new):
    seconds, total, busy = (new[i] - old[i] for i in range(3))
    link = max(b - a for a, b in zip(old[3], new[3])) * 8 / 1e6 / seconds / LINK_MBIT
    return min(100, round(100 * max(busy / max(total, 1), link)))


class Status:
    value = None
    limited = set()

    async def watch(self):
        name = card()
        old = measure(name)
        while True:
            await asyncio.sleep(INTERVAL if self.value is not None else 1)
            new = measure(name)
            self.value, old = load(old, new), new
            self.limited = addresses()

    async def answer(self, reader, writer):
        try:
            # Na obsahu dotazu nezáleží. Každý se dozví jen o vlastní adrese.
            await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), 3)
            address = writer.get_extra_info("peername")[0]
            body = json.dumps({
                "load": self.value,
                "slowed": os.path.exists(SLOWED),
                "limited": address in self.limited,
            }).encode()
            head = f"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {len(body)}\r\n"
            writer.write(head.encode() + b"Cache-Control: no-store\r\nConnection: close\r\n\r\n" + body)
            await asyncio.wait_for(writer.drain(), 3)
        except (asyncio.TimeoutError, asyncio.IncompleteReadError, asyncio.LimitOverrunError, OSError):
            pass
        finally:
            writer.close()


async def main():
    status = Status()
    server = await asyncio.start_server(status.answer, "0.0.0.0", PORT, limit=4096)
    async with server:
        await status.watch()


asyncio.run(main())
