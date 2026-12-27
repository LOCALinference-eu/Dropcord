// Zkouška celého řetězce na jednom počítači, vše jen na 127.0.0.1:
//   klient HTTP → dropcord connect → iroh-relay nebo přímo → dropcord serve → falešný server
//
//   node tests/e2e/tunnel.mjs <cesta k iroh-relay> <cesta k dropcord>
//
// Potřebuje Node.js 22 nebo novější a openssl.
import { spawn, execFile, execFileSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

const [relayBin, appBin] = process.argv.slice(2);
if (!appBin) { console.error('Použití: node tunnel.mjs <iroh-relay> <dropcord>'); process.exit(2); }
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dropcord-e2e-'));
const file = (name) => path.join(dir, name).replaceAll('\\', '/');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const TOKEN = crypto.randomBytes(16).toString('hex');
const MARKER = 'TAJNY-PROMPT-' + crypto.randomBytes(8).toString('hex');
const PORT = { backend: 19434, tls: 18443, http: 18080, plain: 18081, tap: 18082 };
const TLS_RELAY = `https://127.0.0.1:${PORT.tls}`;

let failed = 0;
const check = (name, ok, detail = '') => { if (!ok) failed++; console.log(`${ok ? 'OK   ' : 'CHYBA'} ${name}${detail ? ': ' + detail : ''}`); };

const children = new Set();
function run(bin, args, env = {}) {
  const child = spawn(bin, args, { env: { ...process.env, RELAY_TOKEN: '', ...env } });
  children.add(child);
  child.log = '';
  for (const s of [child.stdout, child.stderr]) s.on('data', (d) => { child.log += d; });
  child.done = new Promise((r) => child.on('exit', (code) => { children.delete(child); child.code = code; r(code); }));
  child.waitFor = async (text, ms = 20_000) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(20)) {
      if (child.log.includes(text)) return true;
      if (child.code !== undefined) return false;
    }
    return false;
  };
  return child;
}
const stop = async (child) => { child.kill(); await child.done; };

// --- falešný inferenční server
const sha256 = (text) => crypto.createHash('sha256').update(text).digest('hex');
const seen = []; // bez dotazů na seznam modelů, na ty se klienti ptají průběžně
const backend = http.createServer(async (req, res) => {
  const entry = { closed: null };
  if (req.url !== '/v1/models') seen.push(entry);
  res.on('close', () => { if (!res.writableFinished) entry.closed = Date.now(); });
  const chunks = [];
  for await (const c of req) chunks.push(c);
  const body = Buffer.concat(chunks);
  res.setHeader('content-type', 'application/json');
  if (req.url === '/v1/models') return res.end(JSON.stringify({ data: ['test', 'tajny', 'nenacteny'].map((id) => ({ id, status: { value: id === 'nenacteny' ? 'unloaded' : 'loaded' } })) }));
  const { model, messages } = JSON.parse(body);
  // Sdílí se jeden model, chování proto určuje začátek zprávy.
  const [, kind, text] = messages[0].content.match(/^(?:(hash|think):)?([^]*)$/);
  if (model !== 'test') return res.writeHead(500).end('{}');
  if (kind === 'hash') return res.end(JSON.stringify({ hash: sha256(text) }));
  if (kind === 'think') return; // dlouho počítá a nic neposílá
  res.writeHead(200, { 'content-type': 'text/event-stream' });
  for (let i = 0; i < 20 && !res.destroyed; i++) { res.write(`data: {"choices":[{"delta":{}}],"sent":${Date.now()}}\n\n`); await sleep(50); }
  res.end('data: [DONE]\n\n');
});
await new Promise((r) => backend.listen(PORT.backend, '127.0.0.1', r));

// --- relaye: jeden s TLS a tokenem, druhý bez TLS za odposlechem
const ssl = (...args) => execFileSync('openssl', args, { stdio: 'pipe', env: { ...process.env, MSYS_NO_PATHCONV: '1' } });
fs.writeFileSync(file('leaf.ext'), 'subjectAltName=IP:127.0.0.1\nbasicConstraints=CA:FALSE\n');
ssl('req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-keyout', file('ca.key'), '-out', file('ca.crt'), '-days', '2', '-subj', '/CN=dropcord test CA');
ssl('req', '-newkey', 'rsa:2048', '-nodes', '-keyout', file('default.key'), '-out', file('leaf.csr'), '-subj', '/CN=relay');
ssl('x509', '-req', '-in', file('leaf.csr'), '-CA', file('ca.crt'), '-CAkey', file('ca.key'), '-CAcreateserial', '-days', '2', '-extfile', file('leaf.ext'), '-out', file('default.crt'));
fs.writeFileSync(file('tls.toml'), `http_bind_addr = "127.0.0.1:${PORT.http}"
enable_quic_addr_discovery = true
enable_metrics = false
access.shared_token = ["${TOKEN}"]
[tls]
https_bind_addr = "127.0.0.1:${PORT.tls}"
cert_mode = "Manual"
cert_dir = "${dir.replaceAll('\\', '/')}"
`);
fs.writeFileSync(file('plain.toml'), `http_bind_addr = "127.0.0.1:${PORT.plain}"\nenable_metrics = false\naccess.shared_token = ["${TOKEN}"]\n`);
const relays = [run(relayBin, ['-c', file('tls.toml')], { RUST_LOG: 'warn' }), run(relayBin, ['-c', file('plain.toml')], { RUST_LOG: 'warn' })];
const wire = [];
const tap = net.createServer((client) => {
  const relay = net.connect(PORT.plain, '127.0.0.1');
  client.pipe(relay); relay.pipe(client);
  relay.on('data', (d) => wire.push(d)); // směr od relaye není maskovaný protokolem WebSocket
  client.on('error', () => relay.destroy()); relay.on('error', () => client.destroy());
});
await new Promise((r) => tap.listen(PORT.tap, '127.0.0.1', r));

// --- nastavení a párování přes příkazy
const cli = async (name, args, env = {}) => (await promisify(execFile)(appBin, [...args, '--data-dir', file(name)], { env: { ...process.env, RELAY_TOKEN: '', ...env } })).stdout;
const fails = (...args) => cli(...args).then(() => '', (err) => err.stderr);
const setup = (name, relay, token) => cli(name, ['setup', '--relay', relay, '--engine', `127.0.0.1:${PORT.backend}`, '--parallel', '64', '--name', 'Hostitel', '--relay-name', 'Firma', '--share-on-battery', 'true'], { RELAY_TOKEN: token });
const link = async (device, ...limits) => (await cli('host', ['pair', device, '--model', 'test', '--model', 'nenacteny', '--model', 'auto', '--max-concurrent', '32', ...limits])).match(/dropcord:\S+/)[0];
const ca = ['--relay-ca', file('ca.crt')];
const serve = (extra, name = 'host') => run(appBin, ['serve', '--data-dir', file(name), ...extra]);
const connect = (name, port, extra, ...target) => run(appBin, ['connect', ...target, '--data-dir', file(name), '--listen', `127.0.0.1:${port}`, ...extra]);
const clientId = (child) => child.log.match(/client ([0-9a-f]{64})/)[1];

const models = (port) => fetch(`http://127.0.0.1:${port}/v1/models`);
const payload = (kind, content, stream, special = ['hash', 'think'].includes(kind), model = special ? 'test' : kind) => ({ method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ model, stream, messages: [{ role: 'user', content: special ? `${kind}:${content}` : content }] }) });
const chat = (port, ...args) => fetch(`http://127.0.0.1:${port}/v1/chat/completions`, payload(...args));
async function stream(port) {
  const started = Date.now(); const delays = []; let first;
  const res = await chat(port, 'test', 'ahoj', true);
  let text = '';
  for await (const c of res.body) {
    first ??= Date.now() - started; const s = Buffer.from(c).toString(); text += s;
    for (const m of s.matchAll(/"sent":(\d+)/g)) delays.push(Date.now() - m[1]);
  }
  return { ok: text.endsWith('data: [DONE]\n\n') && delays.length === 20, first, worst: Math.max(...delays) };
}
async function abort(port, model, after) {
  const count = seen.length;
  const req = http.request({ port, path: '/v1/chat/completions', agent: false, ...payload(model, '', true) }).on('error', () => {});
  req.end(payload(model, '', true).body); req.on('response', (r) => r.on('error', () => {}).resume());
  await sleep(after); const at = Date.now(); req.destroy();
  for (let i = 0; i < 150 && !seen[count]?.closed; i++) await sleep(20);
  return seen[count]?.closed ? seen[count].closed - at : null;
}

try {
  await sleep(500);
  console.log('--- přístup k relayi');
  await Promise.all([['bez tokenu', ''], ['se špatným tokenem', 'spatny']].map(async ([name, token], i) => {
    await setup(`odmitnuty${i}`, TLS_RELAY, token);
    const child = serve([...ca, '--relay-only'], `odmitnuty${i}`);
    check(`hostitel ${name} se nepřipojí`, (await child.done) !== 0 && child.log.includes('rejected the token'));
  }));

  console.log('--- jen přes relay');
  check('bez nastavení se sdílení nespustí', (await fails('host', ['serve'])).includes('dropcord setup'));
  const shown = await setup('host', TLS_RELAY, TOKEN);
  check('nastavení neukáže token a najde modely', !shown.includes(TOKEN) && shown.includes('shared model: test\n') && shown.includes('loaded, but not shared: tajny') && shown.includes('not loaded, so not shared: nenacteny'), shown.trim().split('\n').join(' | '));
  const data = async (...args) => JSON.parse(await cli('host', [...args, '--json']));
  const stopped = await data('status');
  check('stav řekne, že sdílení neběží, a co s tím', !stopped.ready && !stopped.running && stopped.problems.some((p) => p.fix.includes('dropcord serve')) && stopped.shared_models.includes('test'), JSON.stringify(stopped.problems));
  const empty = JSON.parse(await cli('prazdny', ['status', '--json']));
  check('stav bez nastavení navrhne první krok', !empty.configured && empty.problems[0].fix.includes('dropcord setup'));
  const wrong = await fails('host', ['devices', 'pause', 'nikdo', '--json']);
  check('chyba je pro agenta také JSON', JSON.parse(wrong).error.includes('nikdo'), wrong.trim());
  check('neplatnou platnost odmítne', (await fails('host', ['pair', 'x', '--valid-for', '31d'])).includes('30d'));
  const long = await data('pair', 'dlouhy', '--valid-for', '7d', '--tokens-per-day', '1000');
  check('odkaz jde vydat na 7 dní', long.link.startsWith('dropcord:') && Math.abs(long.expires_at - Date.now() / 1000 - 7 * 86400) < 60 && long.warnings.length > 0);
  const [waiting] = (await data('devices')).invites;
  check('nepoužitý odkaz je v seznamu i s limitem', waiting.name === 'dlouhy' && waiting.expires_at === long.expires_at && waiting.access.tokens_per_day === 1000);
  await data('devices', 'remove', 'dlouhy');
  const shownData = JSON.stringify([JSON.parse(await cli('host', ['setup', '--json'], { RELAY_TOKEN: TOKEN })), await data('status'), await data('devices'), await data('usage')]);
  check('údaje pro agenta neobsahují token', !shownData.includes(TOKEN) && JSON.parse(shownData)[2].invites.length === 0);
  check('jiný relay než https odmítne', (await fails('host', ['setup', '--relay', 'http://example.org'])).includes('https'));
  let server = serve([...ca, '--relay-only']);
  check('hostitel připraven', await server.waitFor('relay: connected'), server.log.trim());
  check('druhé spuštění se odmítne', (await fails('host', ['serve'])).includes('already running'));
  const over = [...ca, '--relay-only'], [aliceLink, bobLink, eveLink] = await Promise.all(['alice', 'bob', 'eve'].map((name) => link(name)));
  const a = connect('alice', 21001, over, aliceLink), b = connect('bob', 21002, over, bobLink), e = connect('eve', 21003, over, eveLink);
  check('klienti připojeni', (await Promise.all([a, b].map((c) => c.waitFor('provider: connected')))).every(Boolean), a.log.trim().split('\n').join(' | '));
  const again = connect('mallory', 21006, over, aliceLink);
  check('klient vidí, čí je relay', a.log.includes('through private server "Firma" (127.0.0.1)'));
  check('použitý odkaz znovu nefunguje', (await again.done) !== 0 && again.log.includes('no longer valid'), again.log.trim().split('\n').at(-1));
  await e.waitFor('provider: connected'); await cli('host', ['devices', 'remove', 'eve']);
  await sleep(1500); const works = await data('status'), known = (await data('devices')).devices;
  check('stav běžícího sdílení', works.ready && works.relay.state === 'connected' && works.devices.connected === 2 && known.every((d) => d.connected === 'relay'), JSON.stringify(works.devices));
  const offered = (await (await models(21001)).json()).data.map((m) => m.id);
  check('nabízí se jen jeden model', offered.join() === 'auto,test', offered.join(', '));
  check('klient ukáže skutečný model', await a.waitFor('model: test\n') && a.log.includes('model name for your apps: auto'));
  const count = seen.length;
  check('nenabízený model je odmítnut', (await chat(21001, 'tajny', '')).status === 404 && seen.length === count);
  const unloaded = await chat(21001, 'nenacteny', '');
  check('nenačtený model se nespustí', unloaded.status === 503 && seen.length === count, (await unloaded.json()).error.message);
  check('správa enginu není dostupná', (await fetch('http://127.0.0.1:21001/api/tags')).status === 404 && seen.length === count);
  const s = await stream(21001);
  check('streamování po částech', s.ok && s.worst < 100, `první část ${s.first} ms, největší zpoždění ${s.worst} ms`);
  await models(21002).then((r) => r.text());
  check('hostitel vidí obě zařízení', ['alice', 'bob'].every((device) => server.log.includes(`${device}: connected through the relay`)));
  const before = seen.length;
  const told = await e.waitFor('not allowed', 5000);
  const evil = await Promise.race([chat(21003, 'test', '').then((r) => (r.ok ? 'odpověď' : `chyba ${r.status}`), () => 'spojení odmítnuto'), sleep(5000).then(() => 'bez odpovědi')]);
  check('odebraný klient se k serveru nedostane', evil !== 'odpověď' && seen.length === before && told, evil);
  const many = await Promise.all(Array.from({ length: 30 }, (_, i) => stream(i % 2 ? 21001 : 21002)));
  check('30 souběžných streamů', many.every((m) => m.ok), `největší zpoždění ${Math.max(...many.map((m) => m.worst))} ms`);
  const big = crypto.randomBytes(4 << 20).toString('hex'); const t = Date.now();
  const { hash } = await (await chat(21001, 'hash', big)).json();
  check('8 MB prompt dorazí nepoškozený', hash === sha256(big), `${Date.now() - t} ms`);
  const mid = await abort(21001, 'test', 300), idle = await abort(21001, 'think', 300);
  check('zrušení uprostřed odpovědi dojde k serveru', mid !== null, `${mid} ms`);
  check('zrušení před prvním tokenem dojde k serveru', idle !== null, `${idle} ms`);
  await cli('host', ['devices', 'pause', 'bob']); await sleep(1500);
  const paused = (await models(21002)).status; await cli('host', ['devices', 'resume', 'bob']); await sleep(1500);
  check('pozastavení a obnovení platí za běhu', paused === 403 && (await models(21002)).status === 200);
  await cli('host', ['pause']); await sleep(1500);
  const all = await chat(21001, 'test', ''); await cli('host', ['resume']); await sleep(1500);
  check('pozastavení celého sdílení', all.status === 503 && all.headers.get('retry-after') !== null && (await models(21001)).status === 200, (await all.json()).error.message);
  check('hostitel počítá požadavky', /today: \d+ requests, \d+ input/.test(server.log));
  const spent = (await cli('host', ['devices'])).match(/today: (\d+) requests/)?.[1];
  await stop(server); server = serve([...ca, '--relay-only']); await server.waitFor('relay: connected');
  check('spotřeba přežije pád hostitele', spent > 0 && server.log.includes(`today: ${spent} requests`), `${spent} požadavků`);
  const r0 = Date.now(); let back = null;
  while (Date.now() - r0 < 45_000 && back === null) {
    const ok = await fetch('http://127.0.0.1:21001/v1/models', { signal: AbortSignal.timeout(3000) }).then((r) => r.ok, () => false);
    if (ok) back = Date.now() - r0; else await sleep(200);
  }
  check('obnova po pádu hostitele do 20 s', back !== null && back < 20_000, back === null ? 'do 45 s ne' : `${back} ms`);
  check('nic nešlo přímo', ![server, a, b].some((c) => c.log.includes('connected directly')));

  console.log('--- záloha');
  await setup('zaloha', TLS_RELAY, TOKEN);
  const second = serve([...ca, '--relay-only'], 'zaloha'); await second.waitFor('relay: connected');
  for (const [host, name, port] of [['host', 'prvni', 21007], ['zaloha', 'druhy', 21008]]) {
    const invite = (await cli(host, ['pair', 'zoe'])).match(/dropcord:\S+/)[0];
    const paired = connect('zoe', port, [...over, '--name', name], invite); await paired.waitFor('provider: connected'); await stop(paired);
  }
  check('zálohu je třeba zapnout', JSON.parse(await cli('zoe', ['backup', '--json'])).backup === null);
  await cli('zoe', ['backup', 'prvni', 'druhy']);
  // Výchozí port může na tomto počítači držet spuštěná aplikace.
  const saved = path.join(file('zoe'), 'client.json'), common = 21009, client = JSON.parse(fs.readFileSync(saved, 'utf8'));
  client.backup.listen = `127.0.0.1:${common}`; fs.writeFileSync(saved, JSON.stringify(client));
  const z = run(appBin, ['connect', '--data-dir', file('zoe'), ...over]); await z.waitFor('requests go to prvni');
  check('první v pořadí odpovídá', (await chat(common, 'auto', '')).ok && !(await cli('zaloha', ['devices'])).includes('today: 1 request'));
  // Pád hostitele bez rozloučení: spojení zůstane viset, jako když někdo zavře notebook.
  await stop(server); const lost = Date.now(), moved = await chat(common, 'auto', '');
  check('po pádu odpoví druhý bez chyby', moved.ok && Date.now() - lost < 12_000, `${Date.now() - lost} ms`);
  check('klient řekne, kdo odpovídá', await z.waitFor('requests go to druhy') && /skipped prvni: /.test(z.log), z.log.trim().split('\n').slice(-4).join(' | '));
  await Promise.all([second, z, a, b, e].map(stop));

  console.log('--- přímé spojení');
  const direct = [...ca, '--bind', '127.0.0.1:0'];
  server = serve(direct); await server.waitFor('relay: connected');
  const d = connect('dana', 21004, direct, await link('dana')); await d.waitFor('provider: connected');
  await stream(21004);
  check('přechod z relaye na přímou cestu', await d.waitFor('connected directly', 10_000), d.log.trim().split('\n').join(' | '));
  const ds = await stream(21004);
  check('streamování přímo', ds.ok && ds.worst < 100, `první část ${ds.first} ms, největší zpoždění ${ds.worst} ms`);
  await stop(relays[0]);
  const after = await stream(21004).catch(() => ({ ok: false }));
  check('přímé spojení přežije pád relaye', after.ok);
  await Promise.all([server, d].map(stop));

  console.log('--- co vidí relay');
  await setup('host', `http://127.0.0.1:${PORT.tap}`, TOKEN);
  server = serve(['--relay-only']); await server.waitFor('relay: connected');
  const spied = await link('cyril'), c = connect('cyril', 21005, ['--relay-only'], spied); await c.waitFor('provider: connected');
  const { hash: echoed } = await (await chat(21005, 'hash', MARKER)).json();
  const bytes = Buffer.concat(wire);
  check('prompt dorazil', echoed === sha256(MARKER));
  check('EndpointId klienta je na lince vidět', bytes.includes(Buffer.from(clientId(c), 'hex')), `zachyceno ${bytes.length} B`);
  const secret = JSON.parse(Buffer.from(spied.split('#1.')[1], 'base64url')).s;
  check('párovací tajemství na lince vidět není', !bytes.includes(secret) && !bytes.includes(Buffer.from(secret, 'base64url')));
  check('prompt ani odpověď na lince vidět nejsou', !bytes.includes(MARKER) && !bytes.includes(echoed) && !['/v1/chat/completions', '"messages"', 'application/json'].some((text) => bytes.includes(text)));
} finally {
  await Promise.all([...children].map(stop));
  fs.rmSync(dir, { recursive: true, force: true });
}
console.log(failed ? `\nNeprošlo: ${failed}` : '\nVše prošlo.');
process.exit(failed ? 1 : 0);
