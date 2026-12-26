"""Pustí skutečná pravidla mezi klienta a server a zkusí je obejít.

Tři oddělené sítě: klient (a), firewall (r), relay (s). Sady a denní limit jsou zmenšené,
aby šly zaplnit během několika sekund, jinak platí nftables.conf beze změny.
"""

import json
import os
import re
import subprocess
import sys
import time

SERVER = """
import socket, threading
def serve(port):
    listener = socket.create_server(('0.0.0.0', port), backlog=1000)
    while True:
        connection, _ = listener.accept()
        threading.Thread(target=answer, args=(connection,), daemon=True).start()
def answer(connection):
    try:
        while (order := connection.recv(1)) == b'd':
            for _ in range(400): connection.sendall(bytes(65536))
    except OSError: pass
serve(PORT)
"""
DOWNLOAD = """
import socket, sys, time
c = socket.create_connection(('10.0.0.1', 443), 3, (sys.argv[1], 0)); c.settimeout(1); c.sendall(b'd')
got, end = 0, time.time() + 5
while time.time() < end:
    try: got += len(c.recv(1 << 20))
    except socket.timeout: pass
print(got)
"""
CONNECT = """
import socket, sys, time, select
source, port, count = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
all_ = []
for _ in range(count):
    s = socket.socket(); s.setblocking(False); s.bind((source, 0)); s.connect_ex(('10.0.0.1', port)); all_.append(s)
time.sleep(0.8)
print(sum(1 for s in all_ if s.getsockopt(socket.IPPROTO_TCP, socket.TCP_INFO, 1)[0] == 1))
"""
failed = False


def sh(command, check=True):
    result = subprocess.run(command, shell=True, capture_output=True, text=True)
    if check and result.returncode:
        sys.exit(f"{command}\n{result.stderr}")
    return result.stdout


def at(place, command, check=True):
    return sh(f"ip netns exec {place} {command}", check)


def program(name, code):
    with open(f"/tmp/{name}.py", "w") as file:
        file.write(code)
    return f"python3 /tmp/{name}.py"


def say(ok, what, value):
    global failed
    failed |= not ok
    print("OK   " if ok else "CHYBA", what, value, flush=True)


def fresh():
    """Čistá pravidla, prázdné sady a přesměrování jako od Dockeru."""
    at("r", "nft flush ruleset")
    at("r", "nft -f /tmp/rules.conf")
    at("r", "nft -f /tmp/nat.conf")



def flood():
    at("a", "timeout 3 hping3 -q -S -p 443 --rand-source -i u1000 -c 1500 10.0.0.1", False)


def download(source):
    return int(at("a", f"{download_program} {source}")) / 1e6


for place in "ars":
    sh(f"ip netns add {place}")
    sh(f"ip -n {place} link set lo up")
sh("ip link add a0 netns a type veth peer name r0 netns r")
sh("ip link add s0 netns s type veth peer name r1 netns r")
for place, card, address in [("a", "a0", "10.0.0.2/24"), ("r", "r0", "10.0.0.1/24"), ("r", "r1", "10.1.0.1/24"), ("s", "s0", "10.1.0.2/24")]:
    sh(f"ip -n {place} addr add {address} dev {card}")
    sh(f"ip -n {place} link set {card} up")
for last in range(3, 9):
    sh(f"ip -n a addr add 10.0.0.{last}/24 dev a0")
sh("ip -n a route add default via 10.0.0.1")
sh("ip -n s route add default via 10.1.0.1")
at("r", "sysctl -qw net.ipv4.ip_forward=1 net.ipv4.conf.all.rp_filter=0 net.ipv4.conf.r0.rp_filter=0")
source = "/project/deploy/relay/nftables.conf"
rules = open(source, encoding="utf8").read()
at("r", f"nft -c -f {source}")
small = re.sub(r"size \d+", "size 64", rules).replace("1000 mbytes", "2 mbytes")
open("/tmp/rules.conf", "w", encoding="utf8").write(small)
open("/tmp/nat.conf", "w").write("table ip n {\n chain p {\n type nat hook prerouting priority -100\n iifname r0 tcp dport 443 dnat to 10.1.0.2:443\n }\n}\n")
download_program, connect_program = program("download", DOWNLOAD), program("connect", CONNECT)
for place, port in [("s", 443), ("r", 22), ("r", 8080)]:
    subprocess.Popen(f"ip netns exec {place} {program(f'server{port}', SERVER.replace('PORT', str(port)))}", shell=True)
time.sleep(0.5)

fresh()
got = download("10.0.0.2")
say(2 < got < 4, "nad denním limitem se zpomalí, MB za 5 s:", round(got, 1))
fresh()
flood()
got = download("10.0.0.3")
say(got < 4, "zpomalí se i po záplavě podvržených adres, MB:", round(got, 1))
count = at("r", "nft list set inet guard daily").count("quota")
say(count <= 2, "podvržené adresy se do denní sady nedostaly, zapsaných:", count)

fresh()
flood()
opened = int(at("a", f"{connect_program} 10.0.0.4 443 250"))
say(opened <= 130, "po zaplnění sady nových platí společný limit, navázaných z 250:", opened)

fresh()
opened = int(at("a", f"{connect_program} 10.0.0.5 443 290"))
say(250 <= opened <= 256, "současných spojení z jedné adresy, z 290:", opened)
opened = int(at("a", f"{connect_program} 10.0.0.6 443 100"))
say(opened == 100, "jiná adresa tím není omezená, ze 100:", opened)

opened = int(at("a", f"{connect_program} 10.0.0.7 22 40"))
say(15 <= opened <= 21, "přihlášení z jedné adresy, ze 40:", opened)
opened = int(at("a", f"{connect_program} 10.0.0.8 22 5"))
say(opened == 5, "správce z jiné adresy se přihlásí, z 5:", opened)
opened = int(at("a", f"{connect_program} 10.0.0.8 8080 5"))
say(opened == 5, "údaj o vytížení je dostupný, z 5:", opened)

fresh()
for direction in ("in", "out"):
    at("r", f"nft add rule inet guard month_{direction} goto slow_{direction}")
got = download("10.0.0.2")
say(got < 2, "po vyčerpání měsíčního stropu se zpomalí hned, MB:", round(got, 1))

# Kdo se zeptá na vytížení, dozví se, že je zpomalený právě on.
sh("pkill -f /tmp/server8080", False)
fresh()
# Vytížení linky se měří na kartě s výchozí cestou.
sh("ip -n r route add default via 10.0.0.2")
os.makedirs("/run/relay-limited", exist_ok=True)
sh("chown nobody /run/relay-limited")
# Stejná práva jako ve službě: žádný správce, jen čtení a změny firewallu.
rights = "setpriv --reuid=65534 --clear-groups --inh-caps=-all,+net_admin --ambient-caps=-all,+net_admin --bounding-set=-all,+net_admin"
fast = "sed 's/^INTERVAL = .*/INTERVAL = 1/' /project/deploy/relay"
sh(f"{fast}/relay-limited.py > /tmp/server-limited.py; {fast}/relay-status.py > /tmp/server-status.py")
for run in (f"{rights} python3 /tmp/server-limited.py", "setpriv --reuid=65533 --clear-groups python3 /tmp/server-status.py"):
    subprocess.Popen(f"ip netns exec r {run}", shell=True)
download("10.0.0.2")
time.sleep(4)
ask = program("ask", """
import sys, urllib.request, http.client
c = http.client.HTTPConnection('10.0.0.1', 8080, 3, (sys.argv[1], 0)); c.request('GET', '/'); print(c.getresponse().read().decode())
""")
answers = [json.loads(at("a", f"{ask} 10.0.0.{last}")) for last in (2, 3)]
say([a["limited"] for a in answers] == [True, False], "o zpomalení ví jen ten, koho se týká:", answers)
listed = open("/run/relay-limited/addresses").read().split()
say(listed == ["10.0.0.2"], "v seznamu je jen adresa nad limitem:", listed)
at("r", "nft flush set inet guard daily")
time.sleep(3)
answer = json.loads(at("a", f"{ask} 10.0.0.2"))
say(answer["limited"] is False, "po vypršení limitu to zmizí:", answer)
at("r", "nft delete table inet guard")
time.sleep(2)
say(open("/run/relay-limited/addresses").read() == "", "bez firewallu se nikdo za zpomaleného nevydává", "")
sh("pkill -f /tmp/server", False)
sys.exit(failed)
