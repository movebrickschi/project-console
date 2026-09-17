/** 远端新建 / 重命名用的单段文件名。 */
export function validateRemoteEntryName(name: string): string | null {
  const trimmed = name.trim();
  if (trimmed === "") {
    return "名称不能为空";
  }
  if (trimmed.length > 255) {
    return "名称不能超过 255 个字符";
  }
  if (trimmed === "." || trimmed === "..") {
    return "名称不能是 . 或 ..";
  }
  if (trimmed.includes("/") || trimmed.includes("\\") || trimmed.includes("\0")) {
    return "名称不能包含路径分隔符";
  }
  return null;
}
