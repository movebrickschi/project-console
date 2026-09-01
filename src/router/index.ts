import { createRouter, createWebHashHistory, type RouteRecordRaw } from "vue-router";

const routes: RouteRecordRaw[] = [
  { path: "/", redirect: { name: "projects" } },
  {
    path: "/projects",
    name: "projects",
    component: () => import("../views/ProjectsView.vue"),
    meta: { title: "项目" },
  },
  {
    path: "/projects/:projectId",
    name: "project-detail",
    component: () => import("../views/ProjectDetailView.vue"),
    // `?commandId` is how the runs view points back at the command whose log is
    // open. It rides in the URL rather than in component state so the way back
    // survives a reload the same way the way in does.
    props: (to) => {
      const commandId = to.query["commandId"];
      return {
        projectId: String(to.params["projectId"] ?? ""),
        focusCommandId: typeof commandId === "string" && commandId !== "" ? commandId : null,
      };
    },
    meta: { title: "项目详情" },
  },
  {
    path: "/runs",
    name: "runs",
    component: () => import("../views/RunsView.vue"),
    meta: { title: "运行" },
  },
  {
    path: "/hosts",
    name: "hosts",
    component: () => import("../views/HostsView.vue"),
    meta: { title: "主机" },
  },
  {
    path: "/console",
    name: "console",
    component: () => import("../views/LocalConsoleView.vue"),
    meta: { title: "本地" },
  },
  {
    path: "/ssh",
    name: "ssh",
    component: () => import("../views/SshTerminalView.vue"),
    meta: { title: "终端" },
  },
  { path: "/files", name: "files", redirect: { name: "ssh" } },
  {
    path: "/settings",
    name: "settings",
    component: () => import("../views/SettingsView.vue"),
    meta: { title: "设置" },
  },
  {
    path: "/:pathMatch(.*)*",
    name: "not-found",
    component: () => import("../views/NotFoundView.vue"),
    meta: { title: "未找到" },
  },
];

// Hash history keeps deep links working from the packaged asset protocol.
export const router = createRouter({
  history: createWebHashHistory(),
  routes,
});

router.afterEach((to) => {
  const title = typeof to.meta["title"] === "string" ? to.meta["title"] : null;
  document.title = title === null ? "项目控制台" : `${title} · 项目控制台`;
});
