import { flushPromises } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import type { HostProcess, HostProcessDetails } from "../api/generated";
import { installFakeHost } from "../test/harness";
import { useHostMonitorStore } from "./hostMonitor";

const SESSION = "ssh-session-1";

function sampleProcess(overrides: Partial<HostProcess> = {}): HostProcess {
  return {
    pid: 12,
    ppid: 1,
    user: "app",
    cpuPercentMilli: 0,
    memPercentMilli: 0,
    rssBytes: 1,
    state: "S",
    etimeSecs: null,
    command: "java -jar app.jar",
    kind: "java",
    family: "runtime",
    label: "Java",
    name: null,
    program: null,
    image: null,
    containerId: null,
    unit: null,
    ...overrides,
  };
}

function sampleDetails(pid: number): HostProcessDetails {
  const process = sampleProcess({ pid, command: `cmd-${pid}` });
  return {
    process,
    fullCommand: process.command,
    cwd: `/opt/app-${pid}`,
    exe: "/usr/bin/java",
    env: {},
    logPaths: [`/opt/app-${pid}/logs/error.log`],
    listenAddresses: [],
    image: null,
    threads: null,
    connectionCount: null,
    configPaths: [],
    mounts: [],
    managed: null,
  };
}

describe("hostMonitor process inspect", () => {
  it("keeps list errors off the details pane", async () => {
    installFakeHost({
      "ssh.processes": () => {
        throw { code: 1, message: "list failed" };
      },
      "ssh.processInspect": () => ({ details: sampleDetails(12) }),
    });
    const monitor = useHostMonitorStore();
    await monitor.loadProcesses(SESSION);
    expect(monitor.inspectError?.message).toBe("list failed");
    expect(monitor.processDetailsError).toBeNull();

    const ok = await monitor.inspectProcess(SESSION, 12, "Java");
    expect(ok).toBe(true);
    expect(monitor.processDetails?.cwd).toBe("/opt/app-12");
    expect(monitor.processDetailsError).toBeNull();
    expect(monitor.inspectError?.message).toBe("list failed");
  });

  it("does not let a list refresh hide open details", async () => {
    let processCalls = 0;
    installFakeHost({
      "ssh.processes": () => {
        processCalls += 1;
        if (processCalls > 1) {
          throw { code: 1, message: "refresh failed" };
        }
        return { items: [sampleProcess()] };
      },
      "ssh.processInspect": () => ({ details: sampleDetails(12) }),
    });
    const monitor = useHostMonitorStore();
    await monitor.loadProcesses(SESSION);
    await monitor.inspectProcess(SESSION, 12, "Java");
    await monitor.loadProcesses(SESSION);
    expect(monitor.inspectError?.message).toBe("refresh failed");
    expect(monitor.processDetails?.cwd).toBe("/opt/app-12");
    expect(monitor.processDetailsError).toBeNull();
  });

  it("ignores a stale inspect after a newer pid is requested", async () => {
    let releaseFirst: ((value: HostProcessDetails) => void) | undefined;
    const first = new Promise<HostProcessDetails>((resolve) => {
      releaseFirst = resolve;
    });
    installFakeHost({
      "ssh.processInspect": (params: { pid: number }) => {
        if (params.pid === 1) {
          return first.then((details) => ({ details }));
        }
        return { details: sampleDetails(params.pid) };
      },
    });
    const monitor = useHostMonitorStore();
    const firstInspect = monitor.inspectProcess(SESSION, 1, "A");
    await flushPromises();
    const secondOk = await monitor.inspectProcess(SESSION, 2, "B");
    expect(secondOk).toBe(true);
    expect(monitor.processDetails?.process.pid).toBe(2);
    releaseFirst?.(sampleDetails(1));
    await firstInspect;
    await flushPromises();
    expect(monitor.processDetails?.process.pid).toBe(2);
    expect(monitor.processDetailsLoading).toBe(false);
  });

  it("tails a host log into the detail pane", async () => {
    installFakeHost({
      "ssh.tailLog": (params: { source: string; target: string; lines: number }) => ({
        text: `last lines of ${params.target}`,
        source: params.source,
        target: params.target,
      }),
    });
    const monitor = useHostMonitorStore();
    const ok = await monitor.openLog(SESSION, "file", "/var/log/tuned/tuned.log", "/var/log/tuned/tuned.log");
    expect(ok).toBe(true);
    expect(monitor.logView?.text).toBe("last lines of /var/log/tuned/tuned.log");
    expect(monitor.logFollow).toBe(true);
  });

  it("stops a managed process and refreshes details", async () => {
    const stopped: number[] = [];
    installFakeHost({
      "ssh.processes": () => ({ items: [sampleProcess()] }),
      "ssh.processStop": (params: { pid: number }) => {
        stopped.push(params.pid);
        return { accepted: true };
      },
      "ssh.processInspect": () => ({ details: sampleDetails(12) }),
    });
    const monitor = useHostMonitorStore();
    await monitor.inspectProcess(SESSION, 12, "Java");
    const ok = await monitor.stopProcess(SESSION, 12);
    expect(ok).toBe(true);
    expect(stopped).toEqual([12]);
    expect(monitor.processDetails?.process.pid).toBe(12);
  });

  it("drops in-flight inspect when the pane is closed", async () => {
    let release: ((value: HostProcessDetails) => void) | undefined;
    const pending = new Promise<HostProcessDetails>((resolve) => {
      release = resolve;
    });
    installFakeHost({
      "ssh.processInspect": () => pending.then((details) => ({ details })),
    });
    const monitor = useHostMonitorStore();
    const inflight = monitor.inspectProcess(SESSION, 9, "Java");
    monitor.clearProcessDetails();
    release?.(sampleDetails(9));
    await inflight;
    await flushPromises();
    expect(monitor.processDetails).toBeNull();
    expect(monitor.processDetailsLoading).toBe(false);
  });
});

describe("hostMonitor process watches", () => {
  it("loads watches for the open session and matches them to details", async () => {
    installFakeHost({
      "ssh.listProcessWatches": () => ({
        items: [
          {
            id: "watch-1",
            hostId: "host-1",
            channelId: "channel-1",
            kind: "exe",
            target: "/usr/bin/java\n/opt/app-12",
            label: "Java",
            scope: null,
            createdAt: "2026-07-01T00:00:00Z",
            updatedAt: "2026-07-01T00:00:00Z",
            lastError: null,
          },
        ],
      }),
    });
    const monitor = useHostMonitorStore();
    await monitor.loadWatches(SESSION);
    expect(monitor.watches).toHaveLength(1);
    expect(monitor.watchForDetails(sampleDetails(12))?.id).toBe("watch-1");
  });

  it("drops another session's watches before loading the new ones", async () => {
    let release: (() => void) | undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    installFakeHost({
      "ssh.listProcessWatches": (params: { sessionId: string }) => {
        if (params.sessionId === SESSION) {
          return {
            items: [
              {
                id: "watch-1",
                hostId: "host-1",
                channelId: "channel-1",
                kind: "exe",
                target: "/usr/bin/java\n/opt/app-12",
                label: "Java",
                scope: null,
                createdAt: "2026-07-01T00:00:00Z",
                updatedAt: "2026-07-01T00:00:00Z",
                lastError: null,
              },
            ],
          };
        }
        return gate.then(() => ({ items: [] }));
      },
    });
    const monitor = useHostMonitorStore();
    await monitor.loadWatches(SESSION);
    expect(monitor.watches).toHaveLength(1);

    const pending = monitor.loadWatches("ssh-session-2");
    // The same target on another host must not read as "already watched".
    expect(monitor.watches).toEqual([]);
    expect(monitor.watchForDetails(sampleDetails(12))).toBeNull();
    release?.();
    await pending;
    expect(monitor.watches).toEqual([]);
  });

  it("keeps a watch list failure to itself", async () => {
    installFakeHost({
      "ssh.listProcessWatches": () => {
        throw { code: 1, message: "watch list failed" };
      },
    });
    const monitor = useHostMonitorStore();
    await monitor.loadWatches(SESSION);
    expect(monitor.inspectError).toBeNull();
    expect(monitor.watchError).toBeNull();
    expect(monitor.watches).toEqual([]);
  });

  it("enables a watch on the chosen channel and disables it again", async () => {
    const watched: { pid: number; channelId: string }[] = [];
    const closed: string[] = [];
    installFakeHost({
      "ssh.listProcessWatches": () => ({
        items:
          watched.length > 0 && closed.length === 0
            ? [
                {
                  id: "watch-1",
                  hostId: "host-1",
                  channelId: "channel-ops",
                  kind: "exe",
                  target: "/usr/bin/java\n/opt/app-12",
                  label: "Java",
                  scope: null,
                  createdAt: "2026-07-01T00:00:00Z",
                  updatedAt: "2026-07-01T00:00:00Z",
                  lastError: null,
                },
              ]
            : [],
      }),
      "ssh.watchProcess": (params: { pid: number; channelId: string }) => {
        watched.push({ pid: params.pid, channelId: params.channelId });
        return { watch: { id: "watch-1" } };
      },
      "ssh.unwatchProcess": (params: { watchId: string }) => {
        closed.push(params.watchId);
        return { accepted: true };
      },
    });
    const monitor = useHostMonitorStore();
    expect(await monitor.enableWatch(SESSION, 12, "channel-ops")).toBe(true);
    // The channel is the process's own choice; the daemon must be told which.
    expect(watched).toEqual([{ pid: 12, channelId: "channel-ops" }]);
    expect(monitor.watches).toHaveLength(1);
    expect(monitor.watches[0]?.channelId).toBe("channel-ops");
    expect(await monitor.disableWatch(SESSION, "watch-1")).toBe(true);
    expect(closed).toEqual(["watch-1"]);
    expect(monitor.watches).toEqual([]);
  });

  it("retries a failed process inspect with the same pid and labels", async () => {
    let down = true;
    const host = installFakeHost({
      "ssh.processInspect": (params: { pid: number }) => {
        if (down) {
          throw { code: -32000, message: "ssh exec timed out" };
        }
        return { details: sampleDetails(params.pid) };
      },
    });
    const monitor = useHostMonitorStore();
    expect(await monitor.inspectProcess(SESSION, 42, "Java", "app", "java", null)).toBe(false);
    expect(monitor.processDetailsError?.message).toBe("ssh exec timed out");

    down = false;
    const retried = await monitor.retryProcessDetails(SESSION);
    expect(monitor.processDetailsError?.message ?? null).toBeNull();
    expect(retried).toBe(true);
    await flushPromises();
    expect(monitor.processDetails?.process.pid).toBe(42);
    expect(monitor.processDetailsLabel).toBe("Java");
    expect(monitor.processDetailsError).toBeNull();
    const inspects = host.calls.filter((call) => call.method === "ssh.processInspect");
    expect(inspects).toHaveLength(2);
  });
});
