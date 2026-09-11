import fs from "node:fs";
import path from "node:path";

const bundleRoot = process.argv[2];
const releaseDir = process.argv[3];
const exts = new Set([".exe", ".msi", ".dmg", ".appimage"]);

function walk(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, ent.name);
    if (ent.isDirectory()) walk(p, out);
    else if (exts.has(path.extname(ent.name).toLowerCase()) && !/uninstall/i.test(ent.name)) {
      out.push(p);
    }
  }
  return out;
}

function compareSemver(a, b) {
  const pa = a.split(".").map(Number);
  const pb = b.split(".").map(Number);
  for (let i = 0; i < 3; i++) if (pa[i] !== pb[i]) return pa[i] - pb[i];
  return 0;
}

if (!bundleRoot || !releaseDir) {
  console.error("usage: node collect-release.mjs <bundleRoot> <releaseDir>");
  process.exit(1);
}

const files = walk(bundleRoot);
if (!files.length) {
  console.log(`[collect-release] no installer artifacts under ${bundleRoot}`);
  process.exit(0);
}

fs.mkdirSync(releaseDir, { recursive: true });
for (const file of files) {
  const dest = path.join(releaseDir, path.basename(file));
  fs.copyFileSync(file, dest);
  console.log(`[collect-release] copied ${path.basename(file)}`);
}

let latest = null;
const names = fs.readdirSync(releaseDir);
for (const name of names) {
  const m = name.match(/(\d+\.\d+\.\d+)/);
  if (m && (!latest || compareSemver(m[1], latest) > 0)) latest = m[1];
}

if (latest) {
  for (const name of names) {
    const m = name.match(/(\d+\.\d+\.\d+)/);
    if (m && m[1] !== latest) {
      fs.rmSync(path.join(releaseDir, name), { recursive: true, force: true });
      console.log(`[collect-release] removed old ${name}`);
    }
  }
  console.log(`[collect-release] kept version ${latest} in ${releaseDir}`);
} else {
  console.log(`[collect-release] kept current artifacts in ${releaseDir}`);
}
