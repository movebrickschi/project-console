/**
 * Unix 权限：`ls -l` 十字符串与 mode 数字之间的转换。
 *
 * 文件列表给出的是 `drwxr-xr-x` 这种展示串；改权限对话框按九个 rwx
 * 勾选，写回时再编成 `sftp.chmod` 要的数字。setuid / setgid / sticky
 * 从原串里保留，避免勾选读写时把特殊位清掉。
 */

export interface UnixPermissionBits {
  owner: { r: boolean; w: boolean; x: boolean };
  group: { r: boolean; w: boolean; x: boolean };
  other: { r: boolean; w: boolean; x: boolean };
  setuid: boolean;
  setgid: boolean;
  sticky: boolean;
}

const EMPTY: UnixPermissionBits = {
  owner: { r: false, w: false, x: false },
  group: { r: false, w: false, x: false },
  other: { r: false, w: false, x: false },
  setuid: false,
  setgid: false,
  sticky: false,
};

/** 缺权限串（或无法辨认）时的起点：文件 0644，目录 0755。 */
export function defaultPermissionBits(isDir: boolean): UnixPermissionBits {
  return isDir
    ? parsePermissionString("drwxr-xr-x")
    : parsePermissionString("-rw-r--r--");
}

export function parsePermissionString(value: string): UnixPermissionBits {
  const bits = structuredClone(EMPTY);
  if (value.length < 10) {
    return bits;
  }
  const chars = value.slice(1, 10);
  bits.owner.r = chars[0] === "r";
  bits.owner.w = chars[1] === "w";
  bits.owner.x = isExec(chars[2]);
  bits.setuid = isSpecial(chars[2]);
  bits.group.r = chars[3] === "r";
  bits.group.w = chars[4] === "w";
  bits.group.x = isExec(chars[5]);
  bits.setgid = isSpecial(chars[5]);
  bits.other.r = chars[6] === "r";
  bits.other.w = chars[7] === "w";
  bits.other.x = isExec(chars[8]);
  bits.sticky = isSpecial(chars[8]);
  return bits;
}

export function permissionBitsToMode(bits: UnixPermissionBits): number {
  let mode = 0;
  mode |= triplet(bits.owner) << 6;
  mode |= triplet(bits.group) << 3;
  mode |= triplet(bits.other);
  if (bits.setuid) {
    mode |= 0o4000;
  }
  if (bits.setgid) {
    mode |= 0o2000;
  }
  if (bits.sticky) {
    mode |= 0o1000;
  }
  return mode;
}

/** 三位八进制，如 `644`。特殊位存在时四位，如 `1755`。 */
export function formatModeOctal(mode: number): string {
  const masked = mode & 0o7777;
  if ((masked & 0o7000) !== 0) {
    return masked.toString(8).padStart(4, "0");
  }
  return (masked & 0o777).toString(8).padStart(3, "0");
}

function triplet(group: { r: boolean; w: boolean; x: boolean }): number {
  return (group.r ? 4 : 0) + (group.w ? 2 : 0) + (group.x ? 1 : 0);
}

function isExec(flag: string | undefined): boolean {
  return flag === "x" || flag === "s" || flag === "t";
}

function isSpecial(flag: string | undefined): boolean {
  return flag === "s" || flag === "S" || flag === "t" || flag === "T";
}
