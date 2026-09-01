/**
 * 远端路径的 POSIX 工具。
 *
 * SFTP 路径永远以 `/` 分隔，与运行平台无关；这里绝不引入任何本地路径
 * 语义（Windows 的 `\`、盘符等），本地路径只作为整体字符串透传给守护进程。
 */

/** 以 `/` 拼接一段子路径。 */
export function posixJoin(base: string, name: string): string {
  if (base === "") {
    return name;
  }
  return base.endsWith("/") ? `${base}${name}` : `${base}/${name}`;
}

/** 绝对 POSIX 路径的父目录；根目录的父目录仍是根。 */
export function posixParent(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  if (trimmed === "") {
    return "/";
  }
  const index = trimmed.lastIndexOf("/");
  if (index < 0) {
    return "/";
  }
  return index === 0 ? "/" : trimmed.slice(0, index);
}

/** POSIX 路径的最后一段（文件名）。 */
export function posixBaseName(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  if (trimmed === "") {
    return "/";
  }
  const index = trimmed.lastIndexOf("/");
  return index < 0 ? trimmed : trimmed.slice(index + 1);
}

/** 本地路径（Windows 或 POSIX）的最后一段，用于从上传源文件取文件名。 */
export function localBaseName(path: string): string {
  const segments = path.split(/[\\/]/).filter((segment) => segment !== "");
  return segments.at(-1) ?? path;
}

/** 把绝对路径拆成面包屑段：`[{ label, path }]`，首段是根。 */
export function posixCrumbs(path: string): { label: string; path: string }[] {
  const crumbs: { label: string; path: string }[] = [{ label: "/", path: "/" }];
  let current = "";
  for (const segment of path.split("/")) {
    if (segment === "") {
      continue;
    }
    current += `/${segment}`;
    crumbs.push({ label: segment, path: current });
  }
  return crumbs;
}
