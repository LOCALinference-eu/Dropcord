// Klíč a podpis pro aktualizace jedním klepnutím.
//
//   node tools/sign-update.mjs new <soubor s klíčem>
//   node tools/sign-update.mjs sign <soubor s klíčem> <verze> <složka s vydanými soubory> <výstup>
//
// Soukromý klíč nesmí do repozitáře, na web ani na GitHub. Kdo ho má, může vydat aktualizaci,
// kterou aplikace přijmou. Kdo ho ztratí, už žádnou vydat nemůže.
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from "node:crypto";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

/// Stejný začátek kontroluje aplikace, viz crates/dropcord-core/src/update_file.rs.
const PURPOSE = "dropcord update 1\n";

/// Veřejný klíč tak, jak je zapsaný v programu.
export const publicKey = (key) => Buffer.from(createPublicKey(key).export({ format: "jwk" }).x, "base64url").toString("hex");
export const readKey = (path) => createPrivateKey(readFileSync(path));

/// Obsah souboru update.json. `files` je seznam `{ name, size, sha256 }`.
export function signedList(key, version, files) {
  const listed = files.map(({ name, size, sha256 }) => [name, { size, sha256 }]);
  const signed = JSON.stringify({ version, files: Object.fromEntries(listed) });
  const data = Buffer.from(PURPOSE + signed);
  const signature = sign(null, data, key);
  if (!verify(null, data, createPublicKey(key), signature)) throw new Error("podpis nejde ověřit");
  return `${JSON.stringify({ signed, signature: signature.toString("hex") }, null, 2)}\n`;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const [action, path, version, folder, output] = process.argv.slice(2);
  if (action === "new" && path) {
    if (existsSync(path)) throw new Error(`${path} už existuje, klíč se nepřepisuje`);
    const { privateKey } = generateKeyPairSync("ed25519");
    writeFileSync(path, privateKey.export({ format: "pem", type: "pkcs8" }), { flag: "wx", mode: 0o600 });
    console.log(`veřejný klíč: ${publicKey(privateKey)}`);
  } else if (action === "sign" && output) {
    const files = readdirSync(folder).map((name) => {
      const data = readFileSync(join(folder, name));
      return { name, size: data.length, sha256: createHash("sha256").update(data).digest("hex") };
    });
    writeFileSync(output, signedList(readKey(path), version, files));
    console.log(`verze ${version}, ${files.length} souborů podepsáno`);
  } else {
    console.error("použití je na začátku souboru");
    process.exit(2);
  }
}
