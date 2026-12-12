// Collect third-party license files from the exact locally resolved dependencies.
import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync, existsSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
const entries = new Map(),
  seen = new Set(),
  missing = [];
function collect(root, name, license) {
  const files = readdirSync(root, { withFileTypes: true })
    .filter(
      (f) =>
        f.isFile() &&
        /^(license|licence|notice|copying)([._-]|$)/i.test(f.name),
    )
    .map((f) => f.name)
    .sort();
  if (existsSync(join(root, "LICENSES")))
    files.push(
      ...readdirSync(join(root, "LICENSES"))
        .sort()
        .map((f) => join("LICENSES", f)),
    );
  if (name === "@vue/devtools-api 6.6.4") {
    root = "docs/licenses";
    files.push("vue-devtools.txt");
  }
  if (["uuid-simd 0.8.0", "vsimd 0.8.0"].includes(name)) {
    root = "docs/licenses";
    files.push("simd.txt");
  }
  if (!files.length) missing.push(name + " (" + license + ")");
  for (const file of files) {
    const text = readFileSync(join(root, file), "utf8")
      .trim()
      .replace(/\r/g, "")
      .replace(/[ \t]+$/gm, "");
    if (!entries.has(text)) entries.set(text, []);
    entries.get(text).push(name + " (" + license + ") · " + file);
  }
}
const meta = JSON.parse(
  execFileSync(
    "cargo",
    [
      "metadata",
      "--format-version",
      "1",
      "--filter-platform",
      "x86_64-unknown-linux-gnu",
      "--locked",
    ],
    { maxBuffer: 10e6 },
  ),
);
for (const pkg of meta.packages)
  if (pkg.source)
    collect(
      dirname(pkg.manifest_path),
      pkg.name + " " + pkg.version,
      pkg.license,
    );
function client(pkg, base) {
  let p = base;
  while (!existsSync(join(p, "node_modules", pkg, "package.json"))) {
    if (p === "." || dirname(p) === p) throw Error("Missing " + pkg);
    p = dirname(p);
  }
  const folder = join(p, "node_modules", pkg);
  if (seen.has(folder)) return;
  seen.add(folder);
  const info = JSON.parse(readFileSync(join(folder, "package.json")));
  collect(folder, pkg + " " + info.version, info.license);
  for (const dep of Object.keys(info.dependencies || {})) client(dep, folder);
}
for (const dep of Object.keys(
  JSON.parse(readFileSync("web/package.json")).dependencies,
))
  client(dep, "web");
const notices = [
  "Third-party notices for the Linux build and web dependency tree. Includes build dependencies.",
  ...(missing.length
    ? [
        "Additional package declarations without top-level notice files:",
        ...missing.sort(),
      ]
    : []),
];
for (const [text, paths] of entries)
  notices.push("", ...paths.sort(), "", text);
writeFileSync("THIRD-PARTY-NOTICES.txt", notices.join("\n") + "\n");
console.log(missing);
