import { flushPromises, mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";

import { installFakeHost, sampleCommand, sampleProject, sampleRun } from "../test/harness";
import ProjectDetailView from "./ProjectDetailView.vue";

async function mountView() {
  const wrapper = mount(ProjectDetailView, {
    props: { projectId: "project-1" },
    global: {
      stubs: {
        RouterLink: { template: "<a><slot /></a>" },
      },
      mocks: { $router: { push: () => Promise.resolve() } },
    },
  });
  await flushPromises();
  return wrapper;
}

describe("ProjectDetailView", () => {
  it("shows path, git metadata, tags and the command summary", async () => {
    installFakeHost({
      "projects.get": () => ({
        project: sampleProject({
          tags: ["rust", "desktop"],
          git: { isRepository: true, branch: "release/1.0", remoteUrl: "git@example.com:demo.git" },
        }),
      }),
      "commands.list": () => ({
        items: [
          sampleCommand(),
          sampleCommand({ id: "command-2", name: "测试", args: ["test"], autostart: true }),
        ],
      }),
      "runs.list": () => ({ items: [sampleRun()] }),
    });

    const wrapper = await mountView();

    expect(wrapper.text()).toContain("示例项目");
    expect(wrapper.text()).toContain("C:/work/demo");
    expect(wrapper.text()).toContain("release/1.0");
    expect(wrapper.text()).toContain("git@example.com:demo.git");
    expect(wrapper.text()).toContain("rust");
    expect(wrapper.text()).toContain("desktop");
    expect(wrapper.text()).toContain("开发服务");
    expect(wrapper.text()).toContain("pnpm dev");
    expect(wrapper.text()).toContain("自动启动");
    expect(wrapper.text()).toContain("2 条");
    // The latest run state is summarized next to its command.
    expect(wrapper.text()).toContain("运行中");
  });

  it("reports when the directory is not a git repository", async () => {
    installFakeHost({
      "projects.get": () => ({ project: sampleProject({ git: null, tags: [] }) }),
      "commands.list": () => ({ items: [] }),
      "runs.list": () => ({ items: [] }),
    });

    const wrapper = await mountView();

    expect(wrapper.text()).toContain("不是 Git 仓库");
    expect(wrapper.text()).toContain("还没有命令");
  });

  it("keeps a failed lookup visible with a retry action", async () => {
    installFakeHost({
      "projects.get": () => {
        throw { code: -32004, message: "project was not found" };
      },
    });

    const wrapper = await mountView();

    expect(wrapper.text()).toContain("project was not found");
    expect(wrapper.text()).toContain("重试");
  });
});
