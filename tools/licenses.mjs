// Sepíše licence všech knihoven, které jsou součástí programů pro daný systém.
//
//   node tools/licenses.mjs <cíl překladu>[,<další cíl>] <výstupní soubor> [balíček …]
//
// Například: node tools/licenses.mjs x86_64-unknown-linux-musl LICENSES.txt dropcord-cli
import { execFileSync } from "node:child_process"
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs"
import { dirname, join } from "node:path"

const [target, output, ...programs] = process.argv.slice(2)
if (!output) throw new Error("chybí cíl překladu nebo výstupní soubor")
if (programs.length === 0) programs.push("dropcord-cli", "dropcord-desktop")

const run = (program, ...args) => execFileSync(program, args, { encoding: "utf8", maxBuffer: 1 << 28 })
const metadata = JSON.parse(run("cargo", "metadata", "--format-version", "1", "--locked",
  ...target.split(",").flatMap((name) => ["--filter-platform", name])))
const packages = new Map(metadata.packages.map((item) => [item.id, item]))
const nodes = new Map(metadata.resolve.nodes.map((item) => [item.id, item]))

// Jen to, co se dostane do programu. Knihovny pro zkoušky a sestavení ne.
const used = new Set()
const add = (id) => {
  if (used.has(id)) return
  used.add(id)
  for (const dep of nodes.get(id).deps) if (dep.dep_kinds.some(({ kind }) => kind === null)) add(dep.pkg)
}
for (const id of metadata.workspace_members) if (programs.includes(packages.get(id).name)) add(id)
const libraries = [...used].map((id) => packages.get(id)).filter((item) => item.source)
  .sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version))

const read = (path) => readFileSync(path, "utf8").replaceAll("\r\n", "\n").trim()
const own = (item) => {
  const dir = dirname(item.manifest_path)
  return readdirSync(dir, { withFileTypes: true })
    .filter((file) => file.isFile() && /^(licen[sc]e|copying|unlicense|notice|copyright)/i.test(file.name))
    .map((file) => read(join(dir, file.name))).filter(Boolean)
}
const textOf = (name) => own(metadata.packages.find((item) => item.name === name))
const find = (pattern) => libraries.flatMap(own).find((text) => pattern.test(text))
const mit = (holder) => `MIT License

Copyright (c) ${holder}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`

// Některé balíčky text licence nepřikládají, uvádějí jen její název.
const missing = (item) => {
  if (/\bMIT\b/.test(item.license)) return [mit(`the authors of ${item.name}${item.authors.length ? `: ${item.authors.join(", ").replace(/ <[^>]*>/g, "")}` : ""}`)]
  if (item.license === "MPL-2.0") return [find(/^Mozilla Public License Version 2\.0/i)]
  if (item.name === "alloc-stdlib") return textOf("alloc-no-stdlib")
  throw new Error(`${item.name} nemá text licence (${item.license}), doplňte ho`)
}

const texts = new Map()
const include = (text, name) => {
  if (!text) throw new Error(`${name}: text licence se nenašel`)
  texts.set(text, [...(texts.get(text) ?? []), name])
}
for (const item of libraries) {
  if (!item.license && !item.license_file) throw new Error(`${item.name} neuvádí licenci`)
  const found = own(item)
  for (const text of found.length ? found : missing(item)) include(text, `${item.name} ${item.version}`)
}
// Standardní knihovna Rustu je v každém programu.
const rust = join(run("rustc", "--print", "sysroot").trim(), "share/doc/rust/licenses")
const rustText = (name) => existsSync(join(rust, name)) ? read(join(rust, name)) : undefined
include(rustText("MIT.txt") ?? mit("The Rust Project contributors"), "Rust standard library")
if (target.includes("windows")) {
  include(read(new URL("licenses/webview2.txt", import.meta.url)), "Microsoft Edge WebView2 loader")
  include(read(new URL("licenses/mingw.txt", import.meta.url)), "LLVM and mingw-w64 runtime")
}
if (target.includes("musl")) include(mit("2005-2020 Rich Felker, et al."), "musl libc")

const source = libraries.filter((item) => /MPL/.test(item.license))
  .map((item) => `  ${item.name} ${item.version}: https://crates.io/crates/${item.name}/${item.version}`)
const line = "-".repeat(80)
writeFileSync(output, [
  "Dropcord is available under the MIT License. It includes the software listed below,",
  "each part under its own license.",
  ...(source.length ? ["", "Source code of the parts under the Mozilla Public License 2.0, included unmodified:", ...source] : []),
  "", "Included libraries:", ...libraries.map((item) => `  ${item.name} ${item.version} (${item.license ?? "see text"})`),
  ...[...texts].flatMap(([text, names]) => ["", line, ...names, line, "", text]), "",
].join("\n"))
console.log(`${libraries.length} knihoven, ${texts.size} různých textů licencí`)
