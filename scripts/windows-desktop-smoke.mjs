import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { generateKeyPairSync, randomUUID } from "node:crypto";
import { once } from "node:events";
import { mkdir, mkdtemp, readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { createConnection } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";

const loadFixture = createRequire(join(process.env.DESKTOP_SMOKE_DEPS, "package.json"));
const { Server, utils: { sftp: { STATUS_CODE } } } = loadFixture("ssh2");
const runProgram = promisify(execFile);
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

async function desktopDocument(pid) {
  const script = [
    "$app = Get-Process -Id $env:PROJECT_CONSOLE_SMOKE_PID -ErrorAction Stop",
    "if ($app.MainWindowHandle -eq [IntPtr]::Zero) { throw 'The application window has no handle yet' }",
    "Add-Type -AssemblyName UIAutomationClient",
    "Add-Type -AssemblyName UIAutomationTypes",
    "$element = [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)",
    "$condition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Document)",
    "$document = $element.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)",
    "if ($null -eq $document) { throw 'WebView document unavailable in this window' }",
    "if ($document.Current.Name -notlike '*项目*') { throw ('WebView document title: ' + $document.Current.Name) }",
    "Write-Output 'Project Console WebView document is visible.'",
  ].join("\n");
  const { stdout } = await runProgram("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], {
    env: { ...process.env, PROJECT_CONSOLE_SMOKE_PID: String(pid) },
    timeout: 10_000,
  });
  return stdout.trim();
}

async function connectDaemon(runtime) {
  const socket = createConnection(runtime.endpoint);
  socket.setTimeout(15_000, () => socket.destroy());
  await once(socket, "connect");
  const replies = createInterface({ input: socket })[Symbol.asyncIterator]();
  let sequence = 0;
  async function call(method, params = {}) {
    const id = "desktop-test-" + ++sequence;
    socket.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
    const frame = await replies.next();
    assert(!frame.done, "Daemon disconnected during " + method);
    const reply = JSON.parse(frame.value);
    assert.equal(reply.id, id);
    if (reply.error) throw new Error(method + ": " + reply.error.message);
    return reply.result;
  }
  try {
    await call("system.hello", {
      protocolVersion: runtime.protocolVersion, clientVersion: "desktop-smoke", token: runtime.token,
    });
    return { call, close: () => socket.destroy() };
  } catch (error) {
    socket.destroy();
    throw error;
  }
}

async function withApp(callback) {
  const app = spawn(executable, [], {
    env: { ...process.env, PROJECT_CONSOLE_DATA_DIR: dataRoot },
    stdio: "ignore",
  });
  const exited = once(app, "exit");
  exited.catch(() => {});
  let daemon;
  try {
    const runtime = await waitFor("the desktop-started daemon", async () => {
      if (app.exitCode !== null) throw new Error("The desktop exited with " + app.exitCode);
      return JSON.parse(await readFile(join(dataRoot, "runtime", "runtime.json"), "utf8"));
    });
    console.log(await waitFor("the desktop WebView document", () => desktopDocument(app.pid), 30_000));
    daemon = await connectDaemon(runtime);
    return await callback(daemon.call, runtime.pid);
  } finally {
    daemon?.close();
    if (app.exitCode === null && app.signalCode === null) app.kill();
    await exited.catch(() => {});
  }
}

const marker = "project-console-release-smoke";
const { run: startedRun, daemonPid } = await withApp(async (rpc, daemonPid) => {
  const { project } = await rpc("projects.create", {
    name: "Release smoke", rootPath: projectRoot, description: "", tags: [],
  });
  const { command } = await rpc("commands.create", {
    projectId: project.id, name: "Fixture service",
    program: join(process.env.SystemRoot, "System32", "WindowsPowerShell", "v1.0", "powershell.exe"),
    args: ["-NoProfile", "-NonInteractive", "-Command", "Write-Output '" + marker + "'; Start-Sleep -Seconds 90"],
    cwd: null, env: {}, executionMode: "direct", autostart: false, restartPolicy: "never", stopTimeoutMs: 2000,
  });
  const { run } = await rpc("runs.start", { commandId: command.id });
  await waitFor("local command start", async () => (await rpc("runs.get", { runId: run.id })).run.state === "running");
  return { run, daemonPid };
});

function serveSftp(stream) {
  const name = "example.txt";
  const contents = Buffer.from("Project Console SFTP fixture\n");
  const fileAttrs = { mode: 0o100644, size: contents.length };
  const directoryAttrs = { mode: 0o40755, size: 0 };
  const fileHandle = Buffer.from("file");
  const openDirectories = new Map();
  let directorySequence = 0;
  stream.on("REALPATH", (id, path) => {
    const isFile = path.endsWith(name);
    const filename = isFile ? "/" + name : "/";
    stream.name(id, [{ filename, longname: filename, attrs: isFile ? fileAttrs : directoryAttrs }]);
  });
  for (const event of ["STAT", "LSTAT"]) {
    stream.on(event, (id, path) => stream.attrs(id, path.endsWith(name) ? fileAttrs : directoryAttrs));
  }
  stream.on("OPENDIR", (id) => {
    const handle = Buffer.from("directory-" + ++directorySequence);
    openDirectories.set(handle.toString(), false);
    stream.handle(id, handle);
  });
  stream.on("READDIR", (id, handle) => {
    const key = handle.toString();
    if (!openDirectories.has(key)) {
      stream.status(id, STATUS_CODE.FAILURE);
      return;
    }
    if (openDirectories.get(key)) {
      stream.status(id, STATUS_CODE.EOF);
      return;
    }
    openDirectories.set(key, true);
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
  stream.on("CLOSE", (id, handle) => {
    openDirectories.delete(handle.toString());
    stream.status(id, STATUS_CODE.OK);
  });
}

async function verifyRemoteSessions(rpc) {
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
    const { host } = await rpc("hosts.create", {
      name: "Release fixture", address: "127.0.0.1", port: fixture.address().port,
      username: "release-fixture", authMethod: "password", privateKeyPath: null,
      group: "", tags: [], secret: password, sudoSecret: null,
    });
    hostId = host.id;
    const { session: ssh } = await rpc("ssh.open", { hostId, cols: 80, rows: 24 });
    await waitFor("SSH terminal output", async () => {
      const { chunks } = await rpc("ssh.attach", { sessionId: ssh.id, afterSeq: null });
      return chunks.some(({ dataBase64 }) => Buffer.from(dataBase64, "base64").toString().includes("Project Console SSH fixture"));
    });
    await rpc("ssh.close", { sessionId: ssh.id });
    console.log("SSH terminal output passed against the loopback fixture.");

    const { session: sftp } = await rpc("sftp.open", { hostId });
    await waitFor("the SFTP session to connect", async () => {
      const { items } = await rpc("sftp.sessions");
      const current = items.find(({ id }) => id === sftp.id);
      if (current?.state === "failed") throw new Error(current.error ?? "SFTP connection failed");
      return current?.state === "connected";
    });
    const { entries } = await rpc("sftp.list", { sessionId: sftp.id, path: "/" });
    assert(entries.some(({ name }) => name === "example.txt"), "Unexpected SFTP entries: " + JSON.stringify(entries));
    const result = await rpc("sftp.read", { sessionId: sftp.id, path: "/example.txt" });
    assert.equal(Buffer.from(result.contentBase64, "base64").toString(), "Project Console SFTP fixture\n");
    await rpc("sftp.close", { sessionId: sftp.id });
    console.log("SFTP listing and file read passed against the loopback fixture.");
  } finally {
    if (hostId) await rpc("hosts.delete", { hostId }).catch(() => {});
    for (const client of clients) client.end();
    await new Promise((done) => fixture.close(done));
  }
}

await withApp(async (rpc, currentDaemonPid) => {
  assert.equal(currentDaemonPid, daemonPid);
  const runId = startedRun.id;
  assert.equal((await rpc("runs.get", { runId })).run.state, "running");
  await waitFor("the command log", async () => {
    const { entries } = await rpc("logs.tail", { runId, afterSeq: 0, limit: 20 });
    return entries.some(({ text }) => text.includes(marker));
  });
  await rpc("runs.stop", { runId, force: false });
  console.log("Installed desktop start, command, GUI restart, live logs and stop passed.");
  await verifyRemoteSessions(rpc);
  assert.equal((await rpc("system.shutdown", { force: false })).accepted, true);
});
