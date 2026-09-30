import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import type { CreateProjectParams, ListProjectsParams, Project } from "../api/generated";
import { useConnectionStore } from "../stores/connection";
import { installFakeHost, sampleProject, type FakeHost } from "../test/harness";
import { setDirectoryPickerResult } from "../test/tauri-dialog";
import { setSelect } from "../test/select";
import ProjectsView from "./ProjectsView.vue";

interface ProjectFixtures {
  host: FakeHost;
  listParams: ListProjectsParams[];
  created: CreateProjectParams[];
  archived: string[];
  pinned: { projectId: string; pinned: boolean }[];
  deleted: { projectId: string; permanent: boolean }[];
}

function setup(items: Project[]): ProjectFixtures {
  const listParams: ListProjectsParams[] = [];
  const created: CreateProjectParams[] = [];
  const archived: string[] = [];
  const pinned: { projectId: string; pinned: boolean }[] = [];
  const deleted: { projectId: string; permanent: boolean }[] = [];
  let store = [...items];

  const host = installFakeHost({
    "projects.list": (params: ListProjectsParams) => {
      listParams.push(params);
      const query = params.query?.toLocaleLowerCase() ?? null;
      const filtered = store.filter((project) => {
        if (params.archived === "active" && project.archived) {
          return false;
        }
        if (params.archived === "archived" && !project.archived) {
          return false;
        }
        if (query !== null && !project.name.toLocaleLowerCase().includes(query)) {
          return false;
        }
        return params.tags.every((tag) => project.tags.includes(tag));
      });
      // Mirrors the daemon: pinned projects lead whatever order was asked for.
      const ordered = [...filtered].sort(
        (left, right) => Number(right.pinned) - Number(left.pinned),
      );
      return {
        items: ordered.slice(params.offset, params.offset + params.limit),
        total: ordered.length,
      };
    },
    "projects.create": (params: CreateProjectParams) => {
      created.push(params);
      const project = sampleProject({
        id: `project-${store.length + 1}`,
        name: params.name,
        rootPath: params.rootPath,
        description: params.description,
        tags: params.tags,
      });
      store = [...store, project];
      return { project };
    },
    "projects.archive": (params: { projectId: string }) => {
      archived.push(params.projectId);
      store = store.map((project) =>
        project.id === params.projectId ? { ...project, archived: true } : project,
      );
      return { project: store.find((project) => project.id === params.projectId) };
    },
    "projects.setPinned": (params: { projectId: string; pinned: boolean }) => {
      pinned.push(params);
      store = store.map((project) =>
        project.id === params.projectId ? { ...project, pinned: params.pinned } : project,
      );
      return { project: store.find((project) => project.id === params.projectId) };
    },
    "projects.delete": (params: { projectId: string; permanent: boolean }) => {
      deleted.push(params);
      store = store.filter((project) => project.id !== params.projectId);
      return { deleted: params.permanent };
    },
  });

  return { host, listParams, created, archived, pinned, deleted };
}

async function mountView() {
  const wrapper = mount(ProjectsView, {
    global: { stubs: { RouterLink: { template: "<a><slot /></a>" } } },
  });
  await flushPromises();
  return wrapper;
}

type View = Awaited<ReturnType<typeof mountView>>;

/** Opens a card's overflow menu, where every action but the two frequent ones lives. */
async function openMenu(wrapper: View, index = 0): Promise<void> {
  const card = wrapper.findAll("li.item").at(index);
  await card?.get("[aria-haspopup='menu']").trigger("click");
  await flushPromises();
}

function menuItems(wrapper: View): string[] {
  return wrapper.findAll("[role='menuitem']").map((item) => item.text());
}

async function clickMenuItem(wrapper: View, label: string): Promise<void> {
  const item = wrapper.findAll("[role='menuitem']").find((entry) => entry.text() === label);
  await item?.trigger("click");
  await flushPromises();
}

describe("ProjectsView", () => {
  it("lists projects with git and archive markers", async () => {
    setup([
      sampleProject(),
      sampleProject({
        id: "project-2",
        name: "归档项目",
        archived: true,
        tags: ["legacy"],
        git: null,
      }),
    ]);

    const wrapper = await mountView();

    expect(wrapper.text()).toContain("示例项目");
    expect(wrapper.text()).toContain("main");
    expect(wrapper.text()).not.toContain("归档项目");
    expect(wrapper.text()).toContain("共 1 个项目");
  });

  it("retries the list after a first daemon disconnect", async () => {
    let available = false;
    installFakeHost({
      "projects.list": () => {
        if (!available) {
          throw { code: -32050, message: "the daemon is not connected" };
        }
        return { items: [sampleProject()], total: 1 };
      },
    });

    const wrapper = await mountView();
    expect(wrapper.text()).toContain("the daemon is not connected");
    expect(wrapper.text()).not.toContain("示例项目");

    available = true;
    useConnectionStore().sessionEpoch += 1;
    await flushPromises();

    expect(wrapper.text()).toContain("示例项目");
    expect(wrapper.text()).not.toContain("the daemon is not connected");
  });

  it("sends search, tag and archive filters to the daemon", async () => {
    const fixtures = setup([
      sampleProject(),
      sampleProject({ id: "project-2", name: "另一个项目", tags: ["web"] }),
    ]);

    const wrapper = await mountView();
    fixtures.listParams.length = 0;

    await wrapper.get("#project-search").setValue("另一个");
    await new Promise((resolve) => setTimeout(resolve, 200));
    await flushPromises();

    const latest = fixtures.listParams.at(-1);
    expect(latest?.query).toBe("另一个");
    expect(wrapper.text()).toContain("另一个项目");
    expect(wrapper.text()).not.toContain("示例项目");

    await setSelect(wrapper, "project-archive-filter", "archived");
    await new Promise((resolve) => setTimeout(resolve, 200));
    await flushPromises();
    expect(fixtures.listParams.at(-1)?.archived).toBe("archived");
    expect(wrapper.text()).toContain("没有符合条件的项目");

    await setSelect(wrapper, "project-sort", "updatedAt");
    await new Promise((resolve) => setTimeout(resolve, 200));
    await flushPromises();
    expect(fixtures.listParams.at(-1)?.sort).toBe("updatedAt");
  });

  it("shows the first-run empty state and creates a project through the form", async () => {
    const fixtures = setup([]);
    setDirectoryPickerResult("D:/work/new-project");

    const wrapper = await mountView();
    expect(wrapper.text()).toContain("还没有登记项目");

    await wrapper.get("button.button--primary").trigger("click");
    await flushPromises();

    // Submitting an incomplete form must not reach the daemon.
    await wrapper.get("form").trigger("submit");
    await flushPromises();
    expect(wrapper.text()).toContain("请填写项目名称");
    expect(fixtures.created).toHaveLength(0);

    await wrapper.get("#project-name").setValue("新项目");
    const browse = wrapper
      .findAll("form button")
      .find((button) => button.text() === "选择目录…");
    await browse?.trigger("click");
    await flushPromises();
    expect((wrapper.get("#project-root").element as HTMLInputElement).value).toBe(
      "D:/work/new-project",
    );

    await wrapper.get("#project-tags").setValue("rust");
    await wrapper.get("#project-tags").trigger("keydown", { key: "Enter" });
    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(fixtures.created).toEqual([
      {
        name: "新项目",
        rootPath: "D:/work/new-project",
        description: "",
        tags: ["rust"],
      },
    ]);
    expect(wrapper.text()).toContain("新项目");
  });

  it("surfaces daemon field errors inside the form", async () => {
    const fixtures = setup([]);
    fixtures.host.setHandlers({
      "projects.create": () => {
        throw {
          code: -32022,
          message: "directory does not exist or is not accessible",
          data: { field: "rootPath" },
        };
      },
    });

    const wrapper = await mountView();
    await wrapper.get("button.button--primary").trigger("click");
    await flushPromises();
    await wrapper.get("#project-name").setValue("坏目录");
    await wrapper.get("#project-root").setValue("D:/missing");
    await wrapper.get("form").trigger("submit");
    await flushPromises();

    expect(wrapper.get("#project-root-error").text()).toContain("directory does not exist");
    expect(wrapper.get("#project-root").attributes("aria-invalid")).toBe("true");
  });

  it("requires confirmation before archiving and permanently deleting", async () => {
    const fixtures = setup([sampleProject()]);
    const wrapper = await mountView();

    // Cancelling a destructive confirmation must never reach the daemon.
    await openMenu(wrapper);
    await clickMenuItem(wrapper, "删除");
    expect(wrapper.text()).toContain("永久删除项目");

    const cancel = wrapper.findAll("[role='dialog'] button").at(0);
    await cancel?.trigger("click");
    await flushPromises();
    expect(fixtures.deleted).toHaveLength(0);
    expect(wrapper.find("[role='dialog']").exists()).toBe(false);

    await openMenu(wrapper);
    await clickMenuItem(wrapper, "归档");
    expect(wrapper.text()).toContain("归档项目");
    expect(fixtures.archived).toHaveLength(0);

    const dialogButtons = wrapper.findAll("[role='dialog'] button");
    await dialogButtons.at(-1)?.trigger("click");
    await flushPromises();
    expect(fixtures.archived).toEqual(["project-1"]);
    // The archived project leaves the default (active) list.
    expect(wrapper.findAll("li.item")).toHaveLength(0);
  });

  it("pins a project to the top of the list without confirmation", async () => {
    const fixtures = setup([
      sampleProject({ id: "project-1", name: "阿尔法" }),
      sampleProject({ id: "project-2", name: "贝塔" }),
    ]);
    const wrapper = await mountView();

    await openMenu(wrapper, 1);
    await clickMenuItem(wrapper, "置顶");

    expect(fixtures.pinned).toEqual([{ projectId: "project-2", pinned: true }]);

    const cards = wrapper.findAll("li.item");
    expect(cards.at(0)?.text()).toContain("贝塔");
    expect(cards.at(0)?.text()).toContain("已置顶");

    await openMenu(wrapper, 0);
    expect(menuItems(wrapper)).toContain("取消置顶");
    await clickMenuItem(wrapper, "取消置顶");

    expect(fixtures.pinned.at(-1)).toEqual({ projectId: "project-2", pinned: false });
    expect(wrapper.findAll("li.item").at(0)?.text()).not.toContain("已置顶");
  });

  it("offers no pin control on archived projects", async () => {
    setup([sampleProject({ id: "project-1", name: "旧项目", archived: true })]);
    const wrapper = await mountView();

    await setSelect(wrapper, "project-archive-filter", "archived");
    await new Promise((resolve) => setTimeout(resolve, 200));
    await flushPromises();

    expect(wrapper.get("li.item").text()).toContain("已归档");
    await openMenu(wrapper);
    expect(menuItems(wrapper)).not.toContain("置顶");
    expect(menuItems(wrapper)).toContain("恢复");
  });

  it("loads the next page instead of silently truncating the list", async () => {
    const fixtures = setup(
      Array.from({ length: 201 }, (_, index) =>
        sampleProject({ id: `project-${index}`, name: `项目 ${index}` }),
      ),
    );
    const wrapper = await mountView();

    expect(wrapper.findAll("li.item")).toHaveLength(200);
    expect(wrapper.text()).toContain("已显示 200 / 201 个项目");

    const more = wrapper.findAll("button").find((button) => button.text() === "加载更多");
    await more?.trigger("click");
    await flushPromises();

    expect(fixtures.listParams.at(-1)?.offset).toBe(200);
    expect(wrapper.findAll("li.item")).toHaveLength(201);
    expect(wrapper.text()).not.toContain("加载更多");
  });

  it("asks the host to open the project directory by id, never by path", async () => {
    const fixtures = setup([sampleProject()]);
    const wrapper = await mountView();

    const open = wrapper.findAll("li button").find((button) => button.text() === "打开目录");
    await open?.trigger("click");
    await flushPromises();

    expect(fixtures.host.directoryOpens).toEqual(["project-1"]);
  });

  it("warns that archiving retires the pin", async () => {
    setup([sampleProject({ id: "project-1", name: "阿尔法", pinned: true })]);
    const wrapper = await mountView();

    await openMenu(wrapper);
    await clickMenuItem(wrapper, "归档");

    expect(wrapper.get("[role='dialog']").text()).toContain("取消置顶");
  });

  it("keeps only the everyday action on the card itself", async () => {
    setup([sampleProject()]);
    const wrapper = await mountView();

    const card = wrapper.get("li.item");
    expect(card.findAll(".button").map((button) => button.text())).toEqual(["打开目录", "⋯"]);
    // The destructive action is reachable, just not one stray click away.
    await openMenu(wrapper);
    expect(menuItems(wrapper)).toEqual(["复制路径", "置顶", "编辑", "归档", "删除"]);
  });
});
