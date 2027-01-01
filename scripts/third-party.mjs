// Collects the licence text of every library built into RustleMix.
// Run: node scripts/third-party.mjs
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const run = (args) => execFileSync("cargo", args, { maxBuffer: 1 << 28, encoding: "utf8" });
const targets = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"];
const used = new Set(targets.flatMap((target) => run(["tree", "--locked", "--target", target, "-e", "normal", "--prefix", "none", "-f", "{p}"])
  .split("\n").map((l) => l.trim().split(" ").slice(0, 2).join(" ")).filter(Boolean)));
const metadata = targets.flatMap((target) => JSON.parse(run(["metadata", "--locked", "--format-version", "1", "--filter-platform", target])).packages);
const packages = [...new Map(metadata.map((p) => [p.id, p])).values()];
const texts = new Map();
const bare = [];
for (const p of packages.sort((a, b) => a.name.localeCompare(b.name))) {
  if (p.name === "rustlemix" || !used.has(`${p.name} v${p.version}`)) continue;
  const root = dirname(p.manifest_path);
  const places = [root, join(root, "fonts"), join(root, "LICENSES")].filter((d) => existsSync(d));
  const files = places.flatMap((d) => readdirSync(d).filter((f) => /^(licen[sc]e|copying|notice|copyright|ofl|ufl)/i.test(f) || d.endsWith("LICENSES")).map((f) => join(d, f)))
    .filter((f) => statSync(f).isFile() && !/\.(rs|ttf|otf)$/i.test(f));
  const line = `${p.name} ${p.version} (${p.license ?? "see its licence file"}) ${p.repository ?? ""}`.trim();
  if (!files.length) bare.push(line);
  for (const f of files) {
    const text = readFileSync(f, "utf8").replace(/\r/g, "").trim();
    if (!texts.has(text)) texts.set(text, new Set());
    texts.get(text).add(line);
  }
}
const rule = "=".repeat(78);
let out = "RustleMix is built with these libraries. Each keeps its own licence.\n";
if (bare.length) out += `\n${rule}\nThese name their licence but include no separate text:\n\n${bare.join("\n")}\n`;
for (const [text, names] of texts) out += `\n${rule}\n${[...names].join("\n")}\n${"-".repeat(78)}\n${text}\n`;
writeFileSync("THIRD-PARTY-LICENSES.txt", out);
console.log(`${used.size - 1} libraries, ${texts.size} licence texts, ${bare.length} without one`);
