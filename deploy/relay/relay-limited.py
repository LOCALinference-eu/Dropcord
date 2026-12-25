#!/usr/bin/python3
"""Zapisuje adresy, které firewall kvůli dennímu limitu zpomaluje. Čte je relay-status.py.

Firewall smí číst jen správce sítě, a program, který odpovídá do internetu, jím být nemá.
Proto jsou dva a tento na síti nic neposlouchá. Seznam je jen v paměti serveru.
"""
import json
import os
import subprocess
import time

INTERVAL = 20
LIST = "/run/relay-limited/addresses"
UNITS = {"bytes": 1, "kbytes": 1 << 10, "mbytes": 1 << 20}


def exceeded(quota):
    used = quota.get("used", 0) * UNITS[quota.get("used_unit", "bytes")]
    # Nad limitem jádro hlásí spotřebu rovnou limitu, ne skutečnou.
    return used >= quota["val"] * UNITS[quota["val_unit"]]


def limited():
    command = ["nft", "-j", "list", "set", "inet", "guard", "daily"]
    listing = json.loads(subprocess.run(command, check=True, capture_output=True, timeout=15).stdout)
    known = next(entry["set"] for entry in listing["nftables"] if "set" in entry)
    for item in known.get("elem", []):
        entry = item["elem"]
        if exceeded(entry["quota"]):
            yield entry["val"]


while True:
    try:
        text = "".join(f"{address}\n" for address in limited())
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, StopIteration) as error:
        print("cannot read the firewall:", repr(error), flush=True)
        text = ""
    with open(LIST + ".new", "w") as file:
        file.write(text)
    os.replace(LIST + ".new", LIST)
    time.sleep(INTERVAL)
