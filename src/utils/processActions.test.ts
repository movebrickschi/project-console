import { describe, expect, it } from "vitest";

import type { HostProcess } from "../api/generated";
import { parentDir, processCapabilities } from "./processActions";

function process(overrides: Partial<HostProcess> = {}): HostProcess {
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

describe("processCapabilities", () => {
  it("offers only kill for an unmanaged process", () => {
    const caps = processCapabilities(process(), ["/opt/app/app.log"]);
    expect(caps.canRestart).toBe(false);
    expect(caps.canStop).toBe(false);
    expect(caps.canReload).toBe(false);
    expect(caps.canKill).toBe(true);
    expect(caps.logs.map((item) => item.source)).toEqual(["file"]);
  });

  it("offers restart and journal for a systemd unit", () => {
    const caps = processCapabilities(process({ unit: "tuned.service" }), ["/var/log/tuned/tuned.log"]);
    expect(caps.canRestart).toBe(true);
    expect(caps.canStop).toBe(true);
    expect(caps.logs.map((item) => item.label)).toEqual([
      "/var/log/tuned/tuned.log",
      "journal · tuned.service",
    ]);
  });

  it("offers reload for nginx and leads with ports", () => {
    const caps = processCapabilities(
      process({ kind: "nginx", family: "web", label: "Nginx", unit: "nginx.service" }),
    );
    expect(caps.canReload).toBe(true);
    expect(caps.sections.slice(0, 3)).toEqual(["summary", "managed", "ports"]);
    expect(caps.reloadHint).toContain("systemctl reload nginx.service");
  });

  it("warns before stopping sshd", () => {
    const caps = processCapabilities(
      process({ kind: "sshd", family: "os", label: "SSH", unit: "sshd.service" }),
    );
    expect(caps.isDangerous).toBe(true);
    expect(caps.stopHint).toContain("sshd");
    expect(caps.sections[2]).toBe("unit");
  });

  it("parentDir keeps the directory of a remote path", () => {
    expect(parentDir("/etc/nginx/nginx.conf")).toBe("/etc/nginx");
    expect(parentDir("/etc/nginx/")).toBe("/etc");
    expect(parentDir("/nginx.conf")).toBe("/");
  });

  it("adds container logs when a container id is present", () => {
    const caps = processCapabilities(process({ containerId: "eb802232440d" }));
    expect(caps.canRestart).toBe(true);
    expect(caps.logs.some((item) => item.source === "container")).toBe(true);
  });
});
