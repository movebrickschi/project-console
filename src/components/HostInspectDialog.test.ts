import { DOMWrapper, flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { ErrorCode, type HostProcess, type NotifyChannel } from "../api/generated";
import {
  INSPECT_FRAME_DEFAULT_HEIGHT,
  INSPECT_FRAME_DEFAULT_WIDTH,
  INSPECT_FRAME_KEY,
  INSPECT_PROC_WIDTHS_KEY,
  PROC_WIDTH_DEFAULTS,
} from "../composables/inspectDialogLayout";
import {
  installFakeHost,
  sampleNotifyChannel,
  sampleProcessWatch,
  sampleSshSession,
} from "../test/harness";
import {
  selectOptionLabelsInElement,
  selectValueInElement,
  setSelectInElement,
} from "../test/select";
import HostInspectDialog from "./HostInspectDialog.vue";

const EMPTY_OPS = {
  threads: null,
  connectionCount: null,
  configPaths: [] as string[],
  mounts: [] as string[],
  managed: null,
};

const EMPTY_CONTAINER = {
  restartCount: null,
  health: null,
  startedAt: null,
  mounts: [] as string[],
};

function sampleProcess(overrides: Partial<HostProcess> = {}): HostProcess {
  return {
    pid: 1109,
    ppid: 1,
    user: "root",
    cpuPercentMilli: 400,
    memPercentMilli: 200,
    rssBytes: 10_600_000,
    state: "S",
    etimeSecs: 86_400,
    command: "argusagent",
    kind: "process",
    family: "process",
    label: "进程",
    name: null,
    program: null,
    image: null,
    containerId: null,
    unit: null,
    ...overrides,
  };
}

function setup(items: HostProcess[] = [sampleProcess()]) {
  const killed: Array<{ pid: number; signal: string | null }> = [];
  const restarted: number[] = [];
  installFakeHost({
    "ssh.processes": () => ({ items }),
    "ssh.listProcessWatches": () => ({ items: [] }),
    "ssh.connections": () => ({ items: [] }),
    "ssh.killProcess": (params: { pid: number; signal: string | null }) => {
      killed.push({ pid: params.pid, signal: params.signal });
      return { accepted: true };
    },
    "ssh.processRestart": (params: { pid: number }) => {
      restarted.push(params.pid);
      return { accepted: true };
    },
  });
  return { killed, restarted };
}

async function mountDialog(tab: "processes" | "connections" = "processes") {
  const wrapper = mount(HostInspectDialog, {
    props: { open: true, session: sampleSshSession(), tab },
    attachTo: document.body,
  });
  await flushPromises();
  return wrapper;
}

function dialogText(): string {
  return document.body.textContent ?? "";
}

function queryDialog<T extends Element>(selector: string): T {
  const node = document.body.querySelector(selector);
  if (!(node instanceof Element)) {
    throw new Error(`missing ${selector}`);
  }
  return node as T;
}

describe("HostInspectDialog processes", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.body.innerHTML = "";
  });

  it("lists pid, user, state, cpu, rss memory, start and command", async () => {
    setup();
    await mountDialog();
    const text = dialogText();

    expect(queryDialog<HTMLInputElement>(".search").placeholder).toBe("搜索 PID / 用户 / 命令 / 类型");
    expect(text).toContain("类型");
    expect(text).toContain("PID");
    expect(text).toContain("USER");
    expect(text).toContain("STAT");
    expect(text).toContain("CPU");
    expect(text).toContain("MEM");
    expect(text).toContain("START");
    expect(text).toContain("CMD");
    expect(text).toContain("1109");
    expect(text).toContain("root");
    expect(text).toContain("argusagent");
    expect(text).toContain("10.6 M");
    expect(text).toContain("0.4%");
    expect(text).toContain("结束");
    expect(text).toContain("强制结束");
    expect(text).toContain("as of");
  });

  it("filters by pid user and command", async () => {
    setup([
      sampleProcess(),
      sampleProcess({ pid: 42, user: "lxd", command: "mysqld", rssBytes: 375_000_000 }),
    ]);
    await mountDialog();

    const search = queryDialog<HTMLInputElement>(".search");
    search.value = "mysql";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    await flushPromises();
    expect(dialogText()).toContain("mysqld");
    expect(dialogText()).not.toContain("argusagent");
  });

  it("filters by type label and kind", async () => {
    setup([
      sampleProcess(),
      sampleProcess({
        pid: 99,
        command: "beam.smp -W w -- -root rabbit",
        kind: "rabbitmq",
        family: "queue",
        label: "RabbitMQ",
      }),
    ]);
    await mountDialog();

    const search = queryDialog<HTMLInputElement>(".search");
    search.value = "RabbitMQ";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    await flushPromises();
    expect(dialogText()).toContain("beam.smp");
    expect(dialogText()).not.toContain("argusagent");

    search.value = "rabbitmq";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    await flushPromises();
    expect(dialogText()).toContain("beam.smp");
    expect(dialogText()).not.toContain("argusagent");
  });

  it("shows inspect failures in the pane, not the table banner", async () => {
    installFakeHost({
      "ssh.processes": () => ({ items: [sampleProcess()] }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.processInspect": () => {
        throw {
          code: ErrorCode.NotFound,
          message: "process 1109 is gone",
          data: { reason: "process 1109 is gone" },
        };
      },
    });
    await mountDialog();
    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    expect(document.body.querySelector(".detail .error")?.textContent).toContain("process 1109 is gone");
    const banner = [...document.body.querySelectorAll(".error")].filter((node) => !node.closest(".detail"));
    expect(banner).toHaveLength(0);
  });

  it("shows data.reason when the RPC message is the generic remote failure", async () => {
    installFakeHost({
      "ssh.processes": () => ({ items: [sampleProcess()] }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.processInspect": () => {
        throw {
          code: ErrorCode.SshFailure,
          message: "remote command failed",
          data: { reason: "process 1109 is gone" },
        };
      },
    });
    await mountDialog();
    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    expect(document.body.querySelector(".detail .error")?.textContent).toContain("process 1109 is gone");
    expect(document.body.querySelector(".detail .error")?.textContent).not.toContain("remote command failed");
  });

  it("opens process details from 详情", async () => {
    installFakeHost({
      "ssh.processes": () => ({ items: [sampleProcess()] }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.processInspect": () => ({
        details: {
          process: sampleProcess({ unit: "app.service", kind: "java", family: "runtime", label: "Java" }),
          fullCommand: "java -jar /opt/app/app.jar",
          cwd: "/opt/app",
          exe: "/usr/bin/java",
          env: { JAVA_HOME: "/usr/lib/jvm" },
          logPaths: ["/opt/app/logs/error.log"],
          listenAddresses: ["0.0.0.0:8080"],
          image: null,
          ...EMPTY_OPS,
          threads: 8,
          connectionCount: 5,
          configPaths: ["/opt/app/application.yml"],
          managed: {
            kind: "systemd",
            name: "app.service",
            state: "active",
            subState: "running",
            restarts: 1,
            exitStatus: 0,
            enabled: "enabled",
            fragmentPath: "/usr/lib/systemd/system/app.service",
            startedAt: null,
            health: null,
          },
        },
      }),
    });
    await mountDialog();
    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    const pane = document.body.querySelector(".detail")?.textContent ?? "";
    expect(dialogText()).toContain("/opt/app/app.jar");
    expect(dialogText()).toContain("/opt/app/logs/error.log");
    expect(pane).toContain("重启");
    expect(pane).toContain("停止");
    expect(pane).toContain("实时日志");
    expect(pane).toContain("journal · app.service");
    expect(pane).toMatch(/客户端\s*5/);
    expect(pane).toMatch(/线程\s*8/);
    expect(pane).toContain("active (running)");
    expect(pane).toContain("/opt/app/application.yml");
    expect(pane).toContain("看谁连了上来");
    expect(pane).toContain("告警");
  });

  it("headlines the pane with the process name, list row first then inspect", async () => {
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    installFakeHost({
      "ssh.processes": () => ({
        items: [
          sampleProcess({
            pid: 7,
            kind: "nginx",
            family: "web",
            label: "Nginx",
            name: "shop-nginx",
            program: "nginx",
            image: "nginx:1.25-alpine",
            containerId: "0123456789ab",
            command: "nginx: worker process",
          }),
        ],
      }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.processInspect": async () => {
        await gate;
        return {
          details: {
            process: sampleProcess({
              pid: 7,
              kind: "nginx",
              family: "web",
              label: "Nginx",
              name: "shop-nginx",
              program: "nginx",
              image: "nginx:1.25-alpine",
              containerId: "0123456789ab",
              command: "nginx: worker process",
            }),
            fullCommand: "nginx: worker process",
            cwd: "/",
            exe: "/usr/sbin/nginx",
            env: {},
            logPaths: [],
            listenAddresses: [],
            image: "nginx:1.25-alpine",
            ...EMPTY_OPS,
            managed: {
              kind: "container",
              name: "shop-nginx",
              state: "running",
              subState: null,
              restarts: 0,
              exitStatus: null,
              enabled: null,
              fragmentPath: null,
              startedAt: null,
              health: null,
            },
          },
        };
      },
    });
    await mountDialog();
    // A container row is identified by its image, with the container's own
    // name alongside.
    const cell = document.body.querySelector("tbody td.name");
    expect(cell?.querySelector(".name-primary")?.textContent).toBe("nginx:1.25-alpine");
    expect(cell?.querySelector(".name-secondary")?.textContent?.trim()).toBe("shop-nginx");
    expect(cell?.getAttribute("title")).toBe("nginx:1.25-alpine · shop-nginx");
    expect(document.body.querySelector(".runtime-notice")).toBeNull();

    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    // Still loading, but the headline is there from the row.
    expect(document.body.querySelector(".detail .name")?.textContent).toBe("shop-nginx");
    expect(document.body.querySelector(".detail .program")?.textContent).toBe("nginx:1.25-alpine");
    expect(document.body.querySelector(".detail .pid")?.textContent).toContain("PID 7");

    release();
    await flushPromises();
    expect(document.body.querySelector(".detail .name")?.textContent).toBe("shop-nginx");
    expect(document.body.querySelector(".detail .kind")?.textContent).toBe("Nginx");
    expect(document.body.querySelector(".detail .program")?.textContent).toBe("nginx:1.25-alpine");
    const runtime = document.body.querySelector(".detail .runtime")?.textContent ?? "";
    expect(runtime).toContain("容器名称");
    expect(runtime).toContain("shop-nginx");
    expect(runtime).toContain("镜像名称");
    expect(runtime).toContain("nginx:1.25-alpine");
    expect(runtime).toContain("运行程序");
  });

  it("names every row and explains a runtime that would not answer", async () => {
    installFakeHost({
      "ssh.processes": () => ({
        items: [
          // A container the runtime refused to name: the binary still shows.
          sampleProcess({
            pid: 7,
            kind: "docker",
            family: "container",
            label: "Docker",
            program: "huizhi-open-router",
            containerId: "0123456789ab",
            command: "./huizhi-open-router -conf ./configs",
          }),
          // A unit-managed Java service: unit name first, jar beside it.
          sampleProcess({
            pid: 8,
            kind: "java",
            family: "runtime",
            label: "Java",
            name: "billing",
            program: "billing-1.2.jar",
            unit: "billing.service",
            command: "java -jar /opt/app/billing-1.2.jar",
          }),
        ],
        runtimeNotice:
          "the login user may not talk to docker (not in the docker group, no passwordless sudo)",
      }),
      "ssh.connections": () => ({ items: [] }),
    });
    await mountDialog();
    const cells = [...document.body.querySelectorAll("tbody td.name")];
    expect(cells[0]?.querySelector(".name-primary")?.textContent).toBe("huizhi-open-router");
    expect(cells[0]?.querySelector(".name-secondary")).toBeNull();
    expect(cells[1]?.querySelector(".name-primary")?.textContent).toBe("billing");
    expect(cells[1]?.querySelector(".name-secondary")?.textContent?.trim()).toBe("billing-1.2.jar");

    const notice = document.body.querySelector(".runtime-notice")?.textContent ?? "";
    expect(notice).toContain("docker group");
    expect(notice).toContain("sudo 密码");
    expect(notice).toContain("免密 sudo");
  });

  it("hides the program line when it would only repeat the kind", async () => {
    installFakeHost({
      "ssh.processes": () => ({
        items: [
          sampleProcess({
            pid: 8,
            kind: "nginx",
            family: "web",
            label: "Nginx",
            name: "worker",
            program: "nginx",
            command: "nginx: worker process",
          }),
        ],
      }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.processInspect": () => {
        throw { code: -32030, message: "remote command failed" };
      },
    });
    await mountDialog();
    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    expect(document.body.querySelector(".detail .name")?.textContent).toBe("worker");
    expect(document.body.querySelector(".detail .kind")?.textContent).toBe("Nginx");
    expect(document.body.querySelector(".detail .program")).toBeNull();
  });

  it("tails a log file from the details pane", async () => {
    const tails: Array<{ source: string; target: string }> = [];
    installFakeHost({
      "ssh.processes": () => ({ items: [sampleProcess()] }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.processInspect": () => ({
        details: {
          process: sampleProcess({ unit: "tuned.service", kind: "python", family: "runtime", label: "Python" }),
          fullCommand: "/usr/bin/python2 -Es /usr/sbin/tuned -l -P",
          cwd: "/",
          exe: "/usr/bin/python2.7",
          env: {},
          logPaths: ["/var/log/tuned/tuned.log"],
          listenAddresses: [],
          image: null,
          ...EMPTY_OPS,
        },
      }),
      "ssh.tailLog": (params: { source: string; target: string }) => {
        tails.push({ source: params.source, target: params.target });
        return { text: "tuned started", source: params.source, target: params.target };
      },
    });
    await mountDialog();
    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    const view = [...document.body.querySelectorAll("button")].find((button) =>
      button.textContent?.trim() === "实时日志",
    );
    view?.click();
    await flushPromises();
    expect(tails).toEqual([{ source: "file", target: "/var/log/tuned/tuned.log" }]);
    expect(dialogText()).toContain("tuned started");
    expect(dialogText()).toContain("跟随");
  });

  it("shows reload for nginx", async () => {
    installFakeHost({
      "ssh.processes": () => ({ items: [sampleProcess()] }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.processInspect": () => ({
        details: {
          process: sampleProcess({
            kind: "nginx",
            family: "web",
            label: "Nginx",
            unit: "nginx.service",
          }),
          fullCommand: "nginx: master process",
          cwd: "/",
          exe: "/usr/sbin/nginx",
          env: {},
          logPaths: ["/var/log/nginx/error.log"],
          listenAddresses: ["0.0.0.0:80"],
          image: null,
          ...EMPTY_OPS,
        },
      }),
    });
    await mountDialog();
    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    const pane = document.body.querySelector(".detail")?.textContent ?? "";
    expect(pane).toContain("重载");
    expect(pane).toContain("0.0.0.0:80");
    expect(pane).toContain("Web 服务");
  });

  it("jumps from details to connections for this pid", async () => {
    installFakeHost({
      "ssh.processes": () => ({ items: [sampleProcess()] }),
      "ssh.connections": () => ({
        items: [
          {
            protocol: "tcp",
            localAddress: "0.0.0.0:8080",
            remoteAddress: "10.0.0.2:43210",
            state: "ESTABLISHED",
            pid: 1109,
            process: "java",
            listen: false,
          },
        ],
      }),
      "ssh.processInspect": () => ({
        details: {
          process: sampleProcess({ unit: "app.service" }),
          fullCommand: "java -jar app.jar",
          cwd: "/opt/app",
          exe: "/usr/bin/java",
          env: {},
          logPaths: [],
          listenAddresses: ["0.0.0.0:8080"],
          image: null,
          ...EMPTY_OPS,
          connectionCount: 1,
        },
      }),
    });
    await mountDialog();
    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    const jump = [...document.body.querySelectorAll("button")].find((button) =>
      button.textContent?.trim() === "看谁连了上来",
    );
    jump?.click();
    await flushPromises();
    expect(dialogText()).toContain("10.0.0.2:43210");
    expect(dialogText()).toContain("只看 PID 1109");
    expect(dialogText()).toContain("已连上");
    expect(queryDialog<HTMLInputElement>(".search").value).toBe("");
  });

  it("restarts from the details pane", async () => {
    const restarted: number[] = [];
    installFakeHost({
      "ssh.processes": () => ({ items: [sampleProcess()] }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.processInspect": () => ({
        details: {
          process: sampleProcess({ containerId: "eb802232440d" }),
          fullCommand: "java -jar app.jar",
          cwd: "/app",
          exe: "/usr/bin/java",
          env: {},
          logPaths: [],
          listenAddresses: ["0.0.0.0:8080"],
          image: "repo/app:1",
          ...EMPTY_OPS,
        },
      }),
      "ssh.processRestart": (params: { pid: number }) => {
        restarted.push(params.pid);
        return { accepted: true };
      },
    });
    await mountDialog();
    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    const paneRestart = [...document.body.querySelectorAll("button")].find(
      (button) => button.textContent?.trim() === "重启" && button.closest(".detail"),
    );
    paneRestart?.click();
    await flushPromises();
    expect(dialogText()).toContain("docker/podman restart eb802232440d");
    const confirm = [...document.body.querySelectorAll("button")].find(
      (button) => button.textContent?.trim() === "重启" && !button.closest(".detail"),
    );
    confirm?.click();
    await flushPromises();
    expect(restarted).toEqual([1109]);
  });

  it("opens container details that list every process in that container", async () => {
    const java = sampleProcess({
      pid: 16351,
      command: "java -jar app.jar",
      kind: "java",
      family: "runtime",
      label: "Java",
      containerId: "eb802232440d",
    });
    const nginx = sampleProcess({
      pid: 2,
      command: "nginx: worker process",
      kind: "nginx",
      family: "web",
      label: "Nginx",
      containerId: "eb802232440d",
    });
    installFakeHost({
      "ssh.processes": () => ({ items: [java, nginx] }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.processInspect": (params: { pid: number }) => ({
        details: {
          process: params.pid === 2 ? nginx : java,
          fullCommand: params.pid === 2 ? nginx.command : java.command,
          cwd: "/app",
          exe: "/usr/bin/java",
          env: {},
          logPaths: [],
          listenAddresses: ["0.0.0.0:8080"],
          image: "repo/app:1",
          ...EMPTY_OPS,
        },
      }),
      "ssh.containerInspect": (params: { containerId: string }) => ({
        details: {
          id: params.containerId,
          name: "api",
          runtime: "docker",
          image: "repo/app:1",
          status: "running",
          created: null,
          cwd: "/app",
          logPath: "/var/lib/docker/containers/x/x-json.log",
          listenAddresses: ["0.0.0.0:8080"],
          env: {},
          ...EMPTY_CONTAINER,
          members: [java, nginx],
        },
      }),
    });
    await mountDialog();
    expect([...document.body.querySelectorAll("button")].some((button) => button.textContent?.trim() === "容器")).toBe(true);
    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    const containerLink = [...document.body.querySelectorAll(".detail button")].find(
      (node): node is HTMLButtonElement =>
        node instanceof HTMLButtonElement && (node.textContent?.includes("eb802232440d") ?? false),
    );
    containerLink?.click();
    await flushPromises();
    const pane = document.body.querySelector(".detail")?.textContent ?? "";
    expect(pane).toContain("Docker");
    expect(pane).toContain("api");
    expect(pane).toContain("Java");
    expect(pane).toContain("Nginx");
    expect(pane).toContain("PID 16351");
    const member = [...document.body.querySelectorAll(".detail button")].find(
      (node): node is HTMLButtonElement =>
        node instanceof HTMLButtonElement && (node.textContent?.includes("Nginx") ?? false),
    );
    member?.click();
    await flushPromises();
    expect(document.body.querySelector(".detail")?.textContent).toContain("nginx: worker process");
  });

  it("opens the column picker above the action cells", async () => {
    setup();
    await mountDialog();

    const trigger = document.body.querySelector<HTMLButtonElement>(".actions-col [aria-label='显示的列']");
    trigger?.click();
    await flushPromises();

    const menu = document.body.querySelector("[role='menu']");
    expect(menu).not.toBeNull();
    expect(menu?.textContent).toContain("PID");
    expect(menu?.textContent).toContain("CMD");
    const header = document.body.querySelector(".proc-table th.actions-col");
    expect(header?.contains(menu)).toBe(true);
  });

  it("sends TERM from 结束", async () => {
    const fixtures = setup();
    await mountDialog();

    const end = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "结束");
    end?.click();
    await flushPromises();
    const term = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "发送 TERM");
    term?.click();
    await flushPromises();
    expect(fixtures.killed).toEqual([{ pid: 1109, signal: "TERM" }]);
  });

  it("sends KILL from 强制结束", async () => {
    const fixtures = setup();
    await mountDialog();

    const force = [...document.body.querySelectorAll("button")].find(
      (button) => button.textContent?.trim() === "强制结束",
    );
    force?.click();
    await flushPromises();
    const kill = [...document.body.querySelectorAll("button")].find(
      (button) => button.textContent?.trim() === "发送 KILL",
    );
    kill?.click();
    await flushPromises();
    expect(fixtures.killed).toEqual([{ pid: 1109, signal: "KILL" }]);
  });

  it("lists enabled watches with their channel and can turn one off", async () => {
    const closed: string[] = [];
    installFakeHost({
      "ssh.processes": () => ({ items: [sampleProcess()] }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.listProcessWatches": () => ({
        items: closed.length === 0 ? [sampleProcessWatch({ label: "Nginx" })] : [],
      }),
      "ssh.unwatchProcess": (params: { watchId: string }) => {
        closed.push(params.watchId);
        return { accepted: true };
      },
      "notify.listChannels": () => ({ items: [sampleNotifyChannel()] }),
    });
    await mountDialog();
    expect(dialogText()).toContain("已开启告警");
    expect(dialogText()).toContain("Nginx");
    expect(document.body.querySelector(".watch-list")?.textContent).toContain("→ 运维群");

    const closeWatch = [...document.body.querySelectorAll("button")].find(
      (button) => button.closest(".watch-list") !== null && button.textContent?.trim() === "关闭",
    );
    closeWatch?.click();
    await flushPromises();
    expect(closed).toEqual(["watch-1"]);
    expect(dialogText()).not.toContain("已开启告警");
  });
});

describe("HostInspectDialog process alerts", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.body.innerHTML = "";
  });

  const NGINX_DETAILS = {
    process: sampleProcess({ kind: "nginx", family: "web", label: "Nginx", unit: "nginx.service" }),
    fullCommand: "nginx: master process",
    cwd: "/",
    exe: "/usr/sbin/nginx",
    env: {},
    logPaths: [],
    listenAddresses: ["0.0.0.0:80"],
    image: null,
    ...EMPTY_OPS,
  };

  function setupAlerts(channels: NotifyChannel[]) {
    const watched: { pid: number; channelId: string }[] = [];
    const host = installFakeHost({
      "ssh.processes": () => ({ items: [sampleProcess()] }),
      "ssh.connections": () => ({ items: [] }),
      "ssh.processInspect": () => ({ details: NGINX_DETAILS }),
      "ssh.listProcessWatches": () => ({
        items: watched.map((entry) =>
          sampleProcessWatch({ label: "Nginx", target: "nginx.service", channelId: entry.channelId }),
        ),
      }),
      "ssh.watchProcess": (params: { pid: number; channelId: string }) => {
        watched.push({ pid: params.pid, channelId: params.channelId });
        return { watch: sampleProcessWatch({ channelId: params.channelId }) };
      },
      "notify.listChannels": () => ({ items: [...channels] }),
      "notify.createChannel": (params: { name: string; webhookUrl: string; secret: string | null }) => {
        const channel = sampleNotifyChannel({ id: `channel-${channels.length + 1}`, ...params });
        channels.push(channel);
        return { channel };
      },
    });
    return { host, watched, channels };
  }

  async function openDetails(): Promise<HTMLElement> {
    await mountDialog();
    const detail = [...document.body.querySelectorAll("button")].find((button) => button.textContent === "详情");
    detail?.click();
    await flushPromises();
    const pane = document.body.querySelector<HTMLElement>(".detail");
    if (pane === null) {
      throw new Error("detail pane did not open");
    }
    return pane;
  }

  function paneButton(pane: HTMLElement, text: string): HTMLButtonElement | undefined {
    return [...pane.querySelectorAll("button")].find((button) => button.textContent?.trim() === text);
  }

  it("lets each process pick its own channel when enabling alerts", async () => {
    const fixtures = setupAlerts([
      sampleNotifyChannel({ id: "channel-ops", name: "运维群" }),
      sampleNotifyChannel({ id: "channel-dev", name: "研发群" }),
    ]);
    const pane = await openDetails();

    expect(pane.querySelector("#watch-channel")).not.toBeNull();
    expect(await selectOptionLabelsInElement(pane, "watch-channel")).toEqual([
      "运维群",
      "研发群",
    ]);
    // Nothing is chosen silently for the process: the first channel is only
    // the default, and switching is one change away.
    await setSelectInElement(pane, "watch-channel", "channel-dev");
    await flushPromises();

    paneButton(pane, "开启异常/掉线通知")?.click();
    await flushPromises();
    expect(fixtures.watched).toEqual([{ pid: 1109, channelId: "channel-dev" }]);
    expect(pane.textContent).toContain("已开启");
    expect(pane.textContent).toContain("研发群");
    expect(paneButton(pane, "关闭异常通知")).toBeDefined();
  });

  it("creates the first channel inline and enables the watch on it", async () => {
    const fixtures = setupAlerts([]);
    const pane = await openDetails();

    expect(pane.textContent).toContain("还没有钉钉通知渠道");
    expect(paneButton(pane, "开启异常/掉线通知")?.disabled).toBe(true);

    paneButton(pane, "现在建一个")?.click();
    await flushPromises();
    const name = pane.querySelector<HTMLInputElement>("#channel-name");
    const webhook = pane.querySelector<HTMLInputElement>("#channel-webhook");
    name!.value = "值班群";
    name!.dispatchEvent(new Event("input"));
    webhook!.value = "https://oapi.dingtalk.com/robot/send?access_token=onduty0123456789";
    webhook!.dispatchEvent(new Event("input"));
    pane.querySelector("form[aria-label='新增通知渠道']")?.dispatchEvent(new Event("submit"));

    await vi.waitFor(() => {
      expect(fixtures.channels.map((channel) => channel.name)).toEqual(["值班群"]);
      expect(selectValueInElement(pane, "watch-channel")).toBe("channel-1");
    });
    expect(paneButton(pane, "开启异常/掉线通知")?.disabled).toBe(false);

    paneButton(pane, "开启异常/掉线通知")?.click();
    await flushPromises();
    expect(fixtures.watched).toEqual([{ pid: 1109, channelId: "channel-1" }]);
  });

  it("shows which channel an already enabled watch reports to", async () => {
    const fixtures = setupAlerts([sampleNotifyChannel({ id: "channel-ops", name: "运维群" })]);
    fixtures.watched.push({ pid: 1109, channelId: "channel-ops" });
    const pane = await openDetails();

    expect(pane.textContent).toContain("已开启");
    expect(pane.textContent).toContain("运维群");
    expect(pane.querySelector("#watch-channel")).toBeNull();
    expect(paneButton(pane, "关闭异常通知")).toBeDefined();
  });
});

describe("HostInspectDialog resize", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.body.innerHTML = "";
    Object.defineProperty(window, "innerWidth", { configurable: true, value: 1600 });
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 1000 });
  });

  it("opens at the default size with window and column drag handles", async () => {
    setup();
    await mountDialog();
    const dialog = queryDialog<HTMLElement>(".inspect");
    expect(dialog.style.width).toBe(`${INSPECT_FRAME_DEFAULT_WIDTH}px`);
    expect(dialog.style.height).toBe(`${INSPECT_FRAME_DEFAULT_HEIGHT}px`);
    expect(document.body.querySelector('[data-edge="se"]')).not.toBeNull();
    expect(document.body.querySelector('[aria-label="调整「名称」列宽"]')).not.toBeNull();
  });

  it("follows a south-east drag and remembers the window size", async () => {
    setup();
    await mountDialog();
    const handle = new DOMWrapper(queryDialog<HTMLElement>('[data-edge="se"]'));
    const dialog = queryDialog<HTMLElement>(".inspect");

    await handle.trigger("pointerdown", { button: 0, clientX: 1400, clientY: 860, pointerId: 1 });
    await handle.trigger("pointermove", { clientX: 1500, clientY: 900, pointerId: 1 });
    expect(dialog.style.width).toBe(`${INSPECT_FRAME_DEFAULT_WIDTH + 100}px`);
    expect(dialog.style.height).toBe(`${INSPECT_FRAME_DEFAULT_HEIGHT + 40}px`);

    await handle.trigger("pointerup", { clientX: 1500, clientY: 900, pointerId: 1 });
    expect(JSON.parse(window.localStorage.getItem(INSPECT_FRAME_KEY) ?? "{}")).toEqual({
      width: INSPECT_FRAME_DEFAULT_WIDTH + 100,
      height: INSPECT_FRAME_DEFAULT_HEIGHT + 40,
    });
  });

  it("widens a column from its header handle and remembers the width", async () => {
    setup();
    await mountDialog();
    const handle = new DOMWrapper(queryDialog<HTMLElement>('[aria-label="调整「名称」列宽"]'));
    const table = queryDialog<HTMLElement>(".proc-table");
    const startWidth = Number.parseInt(table.style.width, 10);

    await handle.trigger("pointerdown", { button: 0, clientX: 200, pointerId: 1 });
    await handle.trigger("pointermove", { clientX: 280, pointerId: 1 });
    expect(Number.parseInt(table.style.width, 10)).toBe(startWidth + 80);
    expect(handle.attributes("aria-valuenow")).toBe(String(PROC_WIDTH_DEFAULTS.name + 80));

    await handle.trigger("pointerup", { clientX: 280, pointerId: 1 });
    expect(JSON.parse(window.localStorage.getItem(INSPECT_PROC_WIDTHS_KEY) ?? "{}").name).toBe(
      PROC_WIDTH_DEFAULTS.name + 80,
    );
  });

  it("restores a remembered window size on open", async () => {
    window.localStorage.setItem(INSPECT_FRAME_KEY, JSON.stringify({ width: 880, height: 520 }));
    setup();
    await mountDialog();
    const dialog = queryDialog<HTMLElement>(".inspect");
    expect(dialog.style.width).toBe("880px");
    expect(dialog.style.height).toBe("520px");
  });
});
