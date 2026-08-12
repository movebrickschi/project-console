import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const scriptDirectory = dirname(fileURLToPath(import.meta.url));
const workspaceRoot = resolve(scriptDirectory, "..");
const release = process.argv.includes("--release");
const profile = release ? "release" : "debug";
const executableSuffix = process.platform === "win32" ? ".exe" : "";

const versionDetails = execFileSync("rustc", ["-vV"], {
  cwd: workspaceRoot,
  encoding: "utf8",
});
const hostLine = versionDetails
  .split(/\r?\n/u)
  .find((line) => line.startsWith("host: "));

if (!hostLine) {
  throw new Error("Unable to determine the Rust host target from `rustc -vV`");
}

const hostTarget = hostLine.slice("host: ".length).trim();
const cargoArguments = ["build", "-p", "console-daemon"];
if (release) {
  cargoArguments.push("--release");
}

execFileSync("cargo", cargoArguments, {
  cwd: workspaceRoot,
  stdio: "inherit",
});

const source = join(
  workspaceRoot,
  "target",
  profile,
  `project-console-daemon${executableSuffix}`,
);
const destination = join(
  workspaceRoot,
  "src-tauri",
  "binaries",
  `project-console-daemon-${hostTarget}${executableSuffix}`,
);

if (!existsSync(source)) {
  throw new Error(`Built sidecar was not found at ${source}`);
}

mkdirSync(dirname(destination), { recursive: true });
copyFileSync(source, destination);
console.log(`Prepared Tauri sidecar: ${destination}`);
