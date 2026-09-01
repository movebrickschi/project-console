import { describe, expect, it, vi } from "vitest";

import { sampleHost } from "../test/harness";
import {
  downloadTextFile,
  parseHostSessionJson,
  planHostImport,
  serializeHostSessionJson,
  uniqueHostName,
} from "./hostSessionJson";

describe("parseHostSessionJson", () => {
  it("reads a plain array of host objects", () => {
    const { drafts } = parseHostSessionJson(
      JSON.stringify([
        {
          name: "web",
          host: "10.0.0.1",
          port: 22,
          username: "deploy",
          password: "s3cret",
        },
      ]),
    );
    expect(drafts).toEqual([
      {
        name: "web",
        address: "10.0.0.1",
        port: 22,
        username: "deploy",
        authMethod: "password",
        privateKeyPath: null,
        group: "",
        tags: [],
        secret: "s3cret",
      },
    ]);
  });

  it("uses Electerm bookmarkGroups when the bookmark has no category", () => {
    const { drafts } = parseHostSessionJson(
      JSON.stringify({
        bookmarkGroups: [{ id: "g1", title: "边缘", bookmarkIds: ["b1"] }],
        bookmarks: [{ id: "b1", title: "edge", host: "10.8.0.1", username: "root" }],
      }),
    );
    expect(drafts[0]?.group).toBe("边缘");
  });

  it("reads Electerm bookmark JSON", () => {
    const { drafts } = parseHostSessionJson(
      JSON.stringify({
        bookmarkGroups: [{ id: "default", title: "default", bookmarkIds: ["b1"] }],
        bookmarks: [
          {
            id: "b1",
            title: "生产机",
            host: "192.168.1.8",
            port: 2222,
            username: "root",
            authType: "privateKey",
            privateKeyPath: "C:/keys/id_rsa",
            category: "生产",
            tags: ["k8s"],
          },
        ],
      }),
    );
    expect(drafts).toHaveLength(1);
    expect(drafts[0]).toMatchObject({
      name: "生产机",
      address: "192.168.1.8",
      port: 2222,
      username: "root",
      authMethod: "privateKey",
      privateKeyPath: "C:/keys/id_rsa",
      group: "生产",
      tags: ["k8s"],
    });
  });

  it("reads a FinalShell folder tree", () => {
    const { drafts } = parseHostSessionJson(
      JSON.stringify({
        name: "全部",
        children: [
          {
            name: "汇智",
            children: [
              {
                name: "47.99.40.56",
                host: "47.99.40.56",
                port: 22,
                user_name: "hzhy",
                password: "p@ss",
                connect_type: "SSH",
              },
            ],
          },
        ],
      }),
    );
    expect(drafts).toEqual([
      expect.objectContaining({
        name: "47.99.40.56",
        address: "47.99.40.56",
        username: "hzhy",
        group: "汇智",
        secret: "p@ss",
        authMethod: "password",
      }),
    ]);
  });

  it("reads Termius hosts with a nested ssh block", () => {
    const { drafts } = parseHostSessionJson(
      JSON.stringify({
        groups: [{ id: "g1", label: "edge" }],
        hosts: [
          {
            label: "edge-1",
            address: "203.0.113.9",
            ssh: { port: 2200, username: "ops" },
          },
        ],
      }),
    );
    expect(drafts[0]).toMatchObject({
      name: "edge-1",
      address: "203.0.113.9",
      port: 2200,
      username: "ops",
    });
  });

  it("reads Tabby ssh profiles", () => {
    const { drafts } = parseHostSessionJson(
      JSON.stringify({
        profiles: [
          {
            type: "ssh",
            name: "tabby-box",
            group: "lab",
            options: {
              host: "10.1.2.3",
              user: "ubuntu",
              auth: "publicKey",
              privateKeys: ["~/.ssh/id_ed25519"],
            },
          },
          { type: "local", name: "PowerShell" },
        ],
      }),
    );
    expect(drafts).toHaveLength(1);
    expect(drafts[0]).toMatchObject({
      name: "tabby-box",
      address: "10.1.2.3",
      username: "ubuntu",
      authMethod: "privateKey",
      privateKeyPath: "~/.ssh/id_ed25519",
      group: "lab",
    });
  });

  it("reads OpenSSH-config JSON and skips wildcards", () => {
    const { drafts } = parseHostSessionJson(
      JSON.stringify([
        { Host: "*", HostName: "*", User: "root" },
        {
          Host: "bastion",
          HostName: "bastion.example.com",
          User: "jump",
          Port: "2222",
          IdentityFile: "~/.ssh/bastion",
        },
      ]),
    );
    expect(drafts).toEqual([
      expect.objectContaining({
        name: "bastion",
        address: "bastion.example.com",
        port: 2222,
        username: "jump",
        authMethod: "privateKey",
        privateKeyPath: "~/.ssh/bastion",
      }),
    ]);
  });

  it("defaults port and username, and splits user@host:port", () => {
    const { drafts } = parseHostSessionJson(
      JSON.stringify({ host: "ssh://alice@2001:db8::1", name: "v6" }),
    );
    expect(drafts[0]).toMatchObject({
      name: "v6",
      address: "2001:db8::1",
      port: 22,
      username: "alice",
    });
  });

  it("skips telnet and other non-ssh sessions", () => {
    const { drafts, skippedNonSsh } = parseHostSessionJson(
      JSON.stringify([
        { name: "old", host: "10.0.0.2", type: "telnet" },
        { name: "ok", host: "10.0.0.3", username: "root" },
      ]),
    );
    expect(drafts).toHaveLength(1);
    expect(drafts[0]?.name).toBe("ok");
    expect(skippedNonSsh).toBeGreaterThanOrEqual(1);
  });

  it("dedupes the same endpoint inside one file", () => {
    const { drafts } = parseHostSessionJson(
      JSON.stringify({
        bookmarks: [{ host: "1.1.1.1", username: "root", name: "a" }],
        hosts: [{ host: "1.1.1.1", username: "root", name: "b" }],
      }),
    );
    expect(drafts).toHaveLength(1);
    expect(drafts[0]?.name).toBe("a");
  });

  it("falls back to password auth when privateKey is PEM content", () => {
    const { drafts } = parseHostSessionJson(
      JSON.stringify({
        name: "pem",
        host: "10.0.0.9",
        username: "root",
        authType: "privateKey",
        privateKey: "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----",
      }),
    );
    expect(drafts[0]).toMatchObject({
      authMethod: "password",
      privateKeyPath: null,
    });
  });

  it("rejects empty or non-json input", () => {
    expect(() => parseHostSessionJson("")).toThrow("文件是空的");
    expect(() => parseHostSessionJson("not json")).toThrow("不是有效的 JSON");
  });
});

describe("serializeHostSessionJson", () => {
  it("round-trips through parse and keeps aliases other tools look for", () => {
    const host = sampleHost({
      name: "示例服务器",
      address: "192.168.1.10",
      port: 22,
      username: "root",
      authMethod: "privateKey",
      privateKeyPath: "C:/keys/id_rsa",
      group: "汇智",
      tags: ["centos"],
    });
    const json = serializeHostSessionJson([host]);
    const document = JSON.parse(json) as {
      bookmarks: Array<Record<string, unknown>>;
      bookmarkGroups: Array<{ title: string }>;
    };
    expect(document.bookmarks[0]).toMatchObject({
      title: "示例服务器",
      name: "示例服务器",
      host: "192.168.1.10",
      hostname: "192.168.1.10",
      username: "root",
      user: "root",
      user_name: "root",
      type: "ssh",
      authType: "privateKey",
      identityFile: "C:/keys/id_rsa",
      group: "汇智",
      category: "汇智",
    });
    expect(document.bookmarkGroups.map((group) => group.title)).toContain("汇智");

    const { drafts } = parseHostSessionJson(json);
    expect(drafts).toEqual([
      expect.objectContaining({
        name: "示例服务器",
        address: "192.168.1.10",
        username: "root",
        authMethod: "privateKey",
        privateKeyPath: "C:/keys/id_rsa",
        group: "汇智",
        tags: ["centos"],
      }),
    ]);
  });
});

describe("planHostImport", () => {
  it("skips endpoints that already exist and uniquifies names", () => {
    const existing = [
      sampleHost({ name: "web", address: "10.0.0.1", username: "root" }),
      sampleHost({ id: "host-2", name: "api", address: "10.0.0.2", username: "root" }),
    ];
    const plan = planHostImport(
      [
        {
          name: "web",
          address: "10.0.0.1",
          port: 22,
          username: "root",
          authMethod: "password",
          privateKeyPath: null,
          group: "",
          tags: [],
          secret: null,
        },
        {
          name: "api",
          address: "10.0.0.9",
          port: 22,
          username: "root",
          authMethod: "password",
          privateKeyPath: null,
          group: "",
          tags: [],
          secret: "x",
        },
      ],
      existing,
    );
    expect(plan.skippedDuplicate).toBe(1);
    expect(plan.toCreate).toEqual([
      expect.objectContaining({ name: "api (2)", address: "10.0.0.9", secret: "x" }),
    ]);
  });
});

describe("uniqueHostName", () => {
  it("fits inside the daemon name limit when suffixing", () => {
    const taken = new Set(["a".repeat(100).toLocaleLowerCase()]);
    const name = uniqueHostName("a".repeat(100), taken);
    expect(name.length).toBeLessThanOrEqual(100);
    expect(name.endsWith(" (2)")).toBe(true);
  });
});

describe("downloadTextFile", () => {
  it("clicks a temporary anchor with the given filename", () => {
    const create = vi.fn(() => "blob:test");
    const revoke = vi.fn();
    vi.stubGlobal("URL", { ...URL, createObjectURL: create, revokeObjectURL: revoke });
    const downloads: string[] = [];
    const click = vi
      .spyOn(HTMLAnchorElement.prototype, "click")
      .mockImplementation(function (this: HTMLAnchorElement) {
        downloads.push(this.download);
      });

    downloadTextFile("ssh-sessions.json", "{}\n", "application/json");

    expect(create).toHaveBeenCalled();
    expect(downloads).toEqual(["ssh-sessions.json"]);
    click.mockRestore();
    vi.unstubAllGlobals();
  });
});
