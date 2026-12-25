// Ověří, že relay opravdu odmítá klienty bez platného tokenu.
// /healthz to neukáže: vrací 200 i u relaye otevřeného všem.
//
//   node tests/relay/check-access.mjs https://relay.example.org
//
// Se správným tokenem v proměnné RELAY_TOKEN ověří i to, že oprávněný klient projde.
// S volbou --open naopak ověří, že relay bez tokenu pustí každého (server z nabídky aplikace).
// Návratový kód: 0 v pořádku, 1 špatně nastavený přístup, 2 nepodařilo se zjistit.
// Potřebuje Node.js 22 nebo novější, žádné balíčky. Protokol: iroh-relay-v2 (iroh 1.7.0).
import crypto from 'node:crypto';

const open = process.argv.includes('--open');
const url = process.argv.slice(2).find((arg) => arg !== '--open');
if (!url) {
  console.error('Použití: node check-access.mjs https://relay.example.org');
  process.exit(2);
}

// BLAKE3 derive_key pro vstupy do 64 bajtů (Node ji nemá vestavěnou).
const IV = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
const PERMUTE = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
const MIX = [
  [0, 4, 8, 12], [1, 5, 9, 13], [2, 6, 10, 14], [3, 7, 11, 15],
  [0, 5, 10, 15], [1, 6, 11, 12], [2, 7, 8, 13], [3, 4, 9, 14],
];
const rotr = (x, n) => ((x >>> n) | (x << (32 - n))) >>> 0;

function blake3Block(key, input, mode) {
  const block = Buffer.alloc(64);
  input.copy(block);
  let m = Array.from({ length: 16 }, (_, i) => block.readUInt32LE(i * 4));
  const CHUNK_START = 1, CHUNK_END = 2, ROOT = 8;
  const v = [...key, ...IV.slice(0, 4), 0, 0, input.length, mode | CHUNK_START | CHUNK_END | ROOT];
  for (let round = 0; round < 7; round++) {
    MIX.forEach(([a, b, c, d], i) => {
      v[a] = (v[a] + v[b] + m[2 * i]) >>> 0;     v[d] = rotr(v[d] ^ v[a], 16);
      v[c] = (v[c] + v[d]) >>> 0;                v[b] = rotr(v[b] ^ v[c], 12);
      v[a] = (v[a] + v[b] + m[2 * i + 1]) >>> 0; v[d] = rotr(v[d] ^ v[a], 8);
      v[c] = (v[c] + v[d]) >>> 0;                v[b] = rotr(v[b] ^ v[c], 7);
    });
    m = PERMUTE.map((i) => m[i]);
  }
  return Array.from({ length: 8 }, (_, i) => (v[i] ^ v[i + 8]) >>> 0);
}

function deriveKey(context, material) {
  const contextKey = blake3Block(IV, Buffer.from(context), 32);
  const out = Buffer.alloc(32);
  blake3Block(contextKey, material, 64).forEach((word, i) => out.writeUInt32LE(word, i * 4));
  return out;
}

// Projde celým přihlášením k relayi s čerstvou identitou.
// Vrací 'accepted', 'denied', nebo 'error: …'.
function tryConnect(token) {
  const { privateKey, publicKey } = crypto.generateKeyPairSync('ed25519');
  const endpointId = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32);
  const target = new URL(url);
  target.protocol = target.protocol === 'http:' ? 'ws:' : 'wss:';
  target.pathname = target.pathname.replace(/\/?$/, '/relay');
  if (token) target.searchParams.set('token', token);

  return new Promise((resolve) => {
    const ws = new WebSocket(target, 'iroh-relay-v2');
    ws.binaryType = 'arraybuffer';
    const timer = setTimeout(() => done('error: vypršel čas'), 10_000);
    const done = (result) => { clearTimeout(timer); resolve(result); ws.close(); };
    ws.onmessage = ({ data }) => {
      const frame = Buffer.from(data);
      if (frame[0] === 0) { // výzva k podpisu
        const message = deriveKey('iroh-relay handshake v1 challenge signature', frame.subarray(1));
        const signature = crypto.sign(null, message, privateKey);
        ws.send(Buffer.concat([Buffer.from([1]), endpointId, Buffer.from([64]), signature]));
      } else if (frame[0] === 2) done('accepted');
      else if (frame[0] === 3) done('denied');
    };
    ws.onerror = (e) => done(`error: ${e.message || 'spojení selhalo'}`);
    ws.onclose = (e) => done(`error: spojení zavřeno (${e.code})`);
  });
}

const others = open ? 'accepted' : 'denied';
const checks = [
  ['bez tokenu', undefined, others],
  ['s neplatným tokenem', crypto.randomBytes(16).toString('hex'), others],
];
if (process.env.RELAY_TOKEN) checks.push(['s platným tokenem', process.env.RELAY_TOKEN, 'accepted']);

let exitCode = 0;
for (const [name, token, expected] of checks) {
  const result = await tryConnect(token);
  const unknown = result.startsWith('error');
  console.log(`${result === expected ? 'OK    ' : unknown ? '?     ' : 'CHYBA '} klient ${name}: ${result}`);
  if (result !== expected) exitCode = unknown ? exitCode || 2 : 1;
}
console.log([open ? 'Relay je otevřený všem.' : 'Přístup je omezený správně.', 'Přístup k relayi NENÍ nastavený správně.', 'Nepodařilo se ověřit, zkontrolujte adresu a TLS.'][exitCode]);
process.exitCode = exitCode;
