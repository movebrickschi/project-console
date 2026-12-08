import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { generateKeyPairSync, randomUUID } from "node:crypto";
import { once } from "node:events";
import { mkdir, mkdtemp, readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const loadFixture = createRequire(join(process.env.DESKTOP_SMOKE_DEPS, "package.json"));
const { chromium } = loadFixture("playwright-core");
const { Server, utils: { sftp: { STATUS_CODE } } } = loadFixture("ssh2");
const executable = resolve(process.argv[2]);
const root = await mkdtemp(join(tmpdir(), "project-console-desktop-"));
const dataRoot = join(root, "data");
const projectRoot = join(root, "demo");
await mkdir(projectRoot);

async function waitFor(label, read, timeout = 30_000) {
  const deadline = Date.now() + timeout;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const value = await read();
      if (value) return value;
    } catch (error) {
      lastError = error;
    }
    await delay(250);
  }
  throw new Error("Timed out waiting for " + label, { cause: lastError });
}

async function rpc(page, method, params = {}) {
  return page.evaluate(({ method, params }) => {
    return window.__TAURI_INTERNALS__.invoke("daemon_call", { method, params });
  }, { method, params });
}

async function withApp(callback) {
  const portProbe = createServer();
  portProbe.listen(0, "127.0.0.1");
  await once(portProbe, "listening");
  const { port } = portProbe.address();
  await new Promise((done) => portProbe.close(done));

  const app = spawn(executable, [], {
    env: {
      ...process.env,
      PROJECT_CONSOLE_DATA_DIR: dataRoot,
      WEBVIEW2_USER_DATA_FOLDER: join(root, "webview-" + port),
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=" + port,
    },
    stdio: "ignore",
  });
  const exited = once(app, "exit");
  exited.catch(() => {});
  let browser;
  try {
    const endpoint = "http://127.0.0.1:" + port;
    await waitFor("installed WebView2", async () => {
      if (app.exitCode !== null) throw new Error("The desktop exited with " + app.exitCode);
      const response = await fetch(endpoint + "/json/version", { signal: AbortSignal.timeout(1_000) });
      return response.ok;
    }, 45_000);
    browser = await chromium.connectOverCDP(endpoint);
    const page = await waitFor("application page", () => browser.contexts().flatMap((context) => context.pages())[0]);
    await page.getByRole("heading", { name: "项目", exact: true }).waitFor();
    const status = await waitFor("daemon connection", async () => {
      const status = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke("daemon_status"));
      return status.state === "connected" ? status : null;
    });
    return await callback(page, status);
  } catch (error) {
    const log = await readFile(join(dataRoot, "logs", "gui.log"), "utf8").catch(() => "");
    if (log) console.error(log.split("\n").slice(-14).join("\n"));
    throw error;
  } finally {
    if (app.exitCode === null && app.signalCode === null) app.kill();
    await exited.catch(() => {});
    await browser?.close().catch(() => {});
  }
}

const marker = "project-console-release-smoke";
const { command, run, daemonPid } = await withApp(async (page, status) => {
  const { project } = await rpc(page, "projects.create", {
    name: "Release smoke", rootPath: projectRoot, description: "", tags: [],
  });
  const { command } = await rpc(page, "commands.create", {
    projectId: project.id, name: "Fixture service",
    program: join(process.env.SystemRoot, "System32", "WindowsPowerShell", "v1.0", "powershell.exe"),
    args: ["-NoProfile", "-NonInteractive", "-Command", "Write-Output '" + marker + "'; Start-Sleep -Seconds 90"],
    cwd: null, env: {}, executionMode: "direct", autostart: false, restartPolicy: "never", stopTimeoutMs: 2000,
  });
  const { run } = await rpc(page, "runs.start", { commandId: command.id });
  await waitFor("local command start", async () => (await rpc(page, "runs.get", { runId: run.id })).run.state === "running");
  return { command, run, daemonPid: status.daemonPid };
});

function serveSftp(stream) {
  const name = "example.txt";
  const contents = Buffer.from("Project Console SFTP fixture\n");
  const fileAttrs = { mode: 0o100644, size: contents.length };
  const directoryAttrs = { mode: 0o40755, size: 0 };
  const directoryHandle = Buffer.from("directory");
  const fileHandle = Buffer.from("file");
  let listed = false;
  stream.on("REALPATH", (id, path) => {
    const isFile = path.endsWith(name);
    const filename = isFile ? "/" + name : "/";
    stream.name(id, [{ filename, longname: filename, attrs: isFile ? fileAttrs : directoryAttrs }]);
  });
  for (const event of ["STAT", "LSTAT"]) {
    stream.on(event, (id, path) => stream.attrs(id, path.endsWith(name) ? fileAttrs : directoryAttrs));
  }
  stream.on("OPENDIR", (id) => stream.handle(id, directoryHandle));
  stream.on("READDIR", (id) => {
    if (listed) {
      stream.status(id, STATUS_CODE.EOF);
      return;
    }
    listed = true;
    stream.name(id, [{ filename: name, longname: name, attrs: fileAttrs }]);
  });
  stream.on("OPEN", (id, path) => {
    if (path.endsWith(name)) stream.handle(id, fileHandle);
    else stream.status(id, STATUS_CODE.NO_SUCH_FILE);
  });
  stream.on("FSTAT", (id) => stream.attrs(id, fileAttrs));
  stream.on("READ", (id, _handle, offset, length) => {
    const data = contents.subarray(offset, offset + length);
    if (data.length) stream.data(id, data);
    else stream.status(id, STATUS_CODE.EOF);
  });
  stream.on("CLOSE", (id) => stream.status(id, STATUS_CODE.OK));
}

async function verifyRemoteSessions(page) {
  const password = randomUUID();
  const { privateKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
  const clients = new Set();
  const fixture = new Server({ hostKeys: [privateKey.export({ type: "pkcs1", format: "pem" })] }, (client) => {
    clients.add(client);
    client.on("error", () => {});
    client.once("close", () => clients.delete(client));
    client.on("authentication", (request) => {
      if (request.method === "password" && request.username === "release-fixture" && request.password === password) {
        request.accept();
      } else {
        request.reject(["password"]);
      }
    });
    client.on("session", (accept) => {
      const session = accept();
      session.on("pty", (accept) => accept?.());
      session.on("shell", (accept) => accept().write("Project Console SSH fixture\r\n"));
      session.on("sftp", (accept) => serveSftp(accept()));
    });
  });
  fixture.listen(0, "127.0.0.1");
  await once(fixture, "listening");
  let hostId;
  try {
    const { host } = await rpc(page, "hosts.create", {
      name: "Release fixture", address: "127.0.0.1", port: fixture.address().port,
      username: "release-fixture", authMethod: "password", privateKeyPath: null,
      group: "", tags: [], secret: password, sudoSecret: null,
    });
    hostId = host.id;
    const { session: ssh } = await rpc(page, "ssh.open", { hostId, cols: 80, rows: 24 });
    await waitFor("SSH terminal output", async () => {
      const { chunks } = await rpc(page, "ssh.attach", { sessionId: ssh.id, afterSeq: null });
      return chunks.some(({ dataBase64 }) => Buffer.from(dataBase64, "base64").toString().includes("Project Console SSH fixture"));
    });
    await rpc(page, "ssh.close", { sessionId: ssh.id });
    const { session: sftp } = await rpc(page, "sftp.open", { hostId });
    const { entries } = await rpc(page, "sftp.list", { sessionId: sftp.id, path: "/" });
    assert(entries.some(({ name }) => name === "example.txt"));
    const result = await rpc(page, "sftp.read", { sessionId: sftp.id, path: "/example.txt" });
    assert.equal(Buffer.from(result.contentBase64, "base64").toString(), "Project Console SFTP fixture\n");
    await rpc(page, "sftp.close", { sessionId: sftp.id });
    console.log("SSH terminal and SFTP listing/read passed against the loopback fixture.");
  } finally {
    if (hostId) await rpc(page, "hosts.delete", { hostId }).catch(() => {});
    for (const client of clients) client.end();
    await new Promise((done) => fixture.close(done));
  }
}

await withApp(async (page, status) => {
  assert.equal(status.daemonPid, daemonPid);
  assert.equal((await rpc(page, "runs.get", { runId: run.id })).run.state, "running");
  await page.evaluate((commandId) => { location.hash = "/runs?commandId=" + commandId; }, command.id);
  await page.getByText(marker, { exact: true }).waitFor();
  await rpc(page, "runs.stop", { runId: run.id, force: false });
  console.log("Installed desktop start, command, GUI restart, live logs and stop passed.");
  await verifyRemoteSessions(page);
  assert.equal((await rpc(page, "system.shutdown", { force: false })).accepted, true);
});
