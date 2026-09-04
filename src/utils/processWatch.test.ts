import { describe, expect, it } from "vitest";

import type { HostManagedStatus, HostProcess, HostProcessDetails } from "../api/generated";
import { resolveWatchTarget, watchMatchesDetails, watchReason } from "./processWatch";

function process(overrides: Partial<HostProcess> = {}): HostProcess {
  return {
    pid: 42,
    ppid: 1,
    user: "root",
    cpuPercentMilli: 0,
    memPercentMilli: 0,
    rssBytes: 0,
    state: "S",
    etimeSecs: 10,
    command: "nginx",
    kind: "nginx",
    family: "web",
    label: "Nginx",
    name: null,
    program: null,
    image: null,
    containerId: null,
    unit: null,
    ...overrides,
  };
}

function details(
  item: HostProcess,
  extra: Partial<HostProcessDetails> = {},
): HostProcessDetails {
  return {
    process: item,
    fullCommand: extra.fullCommand ?? item.command,
    cwd: extra.cwd === undefined ? "/" : extra.cwd,
    exe: extra.exe ?? "/usr/sbin/nginx",
    env: extra.env ?? {},
    logPaths: extra.logPaths ?? [],
    listenAddresses: extra.listenAddresses ?? [],
    image: extra.image ?? null,
    threads: extra.threads ?? null,
    connectionCount: extra.connectionCount ?? null,
    configPaths: extra.configPaths ?? [],
    mounts: extra.mounts ?? [],
    managed: extra.managed ?? null,
  };
}

function containerManaged(name: string): HostManagedStatus {
  return {
    kind: "container",
    name,
    state: "running",
    subState: null,
    restarts: null,
    exitStatus: null,
    enabled: null,
    fragmentPath: null,
    startedAt: null,
    health: null,
  };
}

describe("resolveWatchTarget", () => {
  it("prefers a stable container name over a systemd unit", () => {
    const resolved = resolveWatchTarget(
      details(
        process({ containerId: "0123456789ab", unit: "docker.service" }),
        { managed: containerManaged("web") },
      ),
    );
    expect(resolved).toEqual({ kind: "container", target: "web", label: "web" });
  });

  it("uses the container id when the managed name is a hex id", () => {
    const resolved = resolveWatchTarget(
      details(process({ containerId: "0123456789ab" }), {
        managed: containerManaged("0123456789ab"),
      }),
    );
    expect(resolved?.target).toBe("0123456789ab");
  });

  it("watches a systemd unit", () => {
    const resolved = resolveWatchTarget(
      details(process({ unit: "nginx.service" }), {
        managed: {
          kind: "systemd",
          name: "nginx.service",
          state: "active",
          subState: null,
          restarts: null,
          exitStatus: null,
          enabled: null,
          fragmentPath: null,
          startedAt: null,
          health: null,
        },
      }),
    );
    expect(resolved).toEqual({
      kind: "systemd",
      target: "nginx.service",
      label: "Nginx",
    });
  });

  it("rejects a bare interpreter", () => {
    expect(
      resolveWatchTarget(
        details(process(), {
          exe: "/usr/bin/java",
          cwd: null,
          fullCommand: "/usr/bin/java",
          managed: null,
        }),
      ),
    ).toBeNull();
    expect(
      watchReason(
        details(process(), {
          exe: "/usr/bin/java",
          cwd: null,
          fullCommand: "/usr/bin/java",
          managed: null,
        }),
      ),
    ).toContain("无法看守");
  });

  it("accepts java with a jar argument", () => {
    const resolved = resolveWatchTarget(
      details(process(), {
        exe: "/usr/bin/java",
        cwd: null,
        fullCommand: "/usr/bin/java -jar /opt/app/app.jar",
        managed: null,
      }),
    );
    expect(resolved).toEqual({
      kind: "exe",
      target: "/usr/bin/java\n/opt/app/app.jar",
      label: "Nginx",
    });
  });

  it("does not let a root cwd stand in for an interpreter discriminator", () => {
    expect(
      resolveWatchTarget(
        details(process(), { exe: "/usr/bin/java", cwd: "/", fullCommand: "/usr/bin/java" }),
      ),
    ).toBeNull();
    expect(
      resolveWatchTarget(
        details(process(), {
          exe: "/usr/bin/java",
          cwd: "/",
          fullCommand: "/usr/bin/java -jar /opt/app/app.jar",
        }),
      )?.target,
    ).toBe("/usr/bin/java\n/opt/app/app.jar");
    expect(
      resolveWatchTarget(
        details(process(), { exe: "/usr/sbin/nginx", cwd: "/", fullCommand: "/usr/sbin/nginx" }),
      )?.target,
    ).toBe("/usr/sbin/nginx\n/");
  });

  it("skips the per-user systemd manager and falls back to the executable", () => {
    const resolved = resolveWatchTarget(
      details(process({ unit: "user@1000.service" }), {
        exe: "/usr/bin/java",
        cwd: "/opt/app",
        fullCommand: "/usr/bin/java -jar app.jar",
        managed: {
          kind: "systemd",
          name: "user@1000.service",
          state: "active",
          subState: null,
          restarts: null,
          exitStatus: null,
          enabled: null,
          fragmentPath: null,
          startedAt: null,
          health: null,
        },
      }),
    );
    expect(resolved).toEqual({ kind: "exe", target: "/usr/bin/java\n/opt/app", label: "Nginx" });
  });

  it("blocks Windows hosts even when identity is resolvable", () => {
    const item = details(process({ unit: "nginx.service" }));
    expect(watchReason(item, "Windows 10.0.19045")).toContain("Windows");
    expect(watchReason(item, "Ubuntu 22.04")).toBeNull();
  });

  it("matches a stored watch to live details", () => {
    const item = details(process({ unit: "nginx.service" }), {
      managed: {
        kind: "systemd",
        name: "nginx.service",
        state: "active",
        subState: null,
        restarts: null,
        exitStatus: null,
        enabled: null,
        fragmentPath: null,
        startedAt: null,
        health: null,
      },
    });
    expect(
      watchMatchesDetails(
        {
          id: "watch-1",
          hostId: "host-1",
          channelId: "channel-1",
          kind: "systemd",
          target: "nginx.service",
          label: "Nginx",
          scope: "system",
          createdAt: "2026-07-01T00:00:00Z",
          updatedAt: "2026-07-01T00:00:00Z",
          lastError: null,
        },
        item,
      ),
    ).toBe(true);
  });
});
