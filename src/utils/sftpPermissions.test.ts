import { describe, expect, it } from "vitest";

import {
  defaultPermissionBits,
  formatModeOctal,
  parsePermissionString,
  permissionBitsToMode,
} from "./sftpPermissions";

describe("sftpPermissions", () => {
  it("round-trips common file and directory modes", () => {
    expect(permissionBitsToMode(parsePermissionString("-rw-r--r--"))).toBe(0o644);
    expect(permissionBitsToMode(parsePermissionString("-rwxr-xr-x"))).toBe(0o755);
    expect(permissionBitsToMode(parsePermissionString("drwxr-xr-x"))).toBe(0o755);
    expect(permissionBitsToMode(parsePermissionString("----------"))).toBe(0);
  });

  it("keeps setuid, setgid and sticky bits from the display string", () => {
    expect(permissionBitsToMode(parsePermissionString("-rwsr-xr-x"))).toBe(0o4755);
    expect(permissionBitsToMode(parsePermissionString("-rwSr-xr-x"))).toBe(0o4655);
    expect(permissionBitsToMode(parsePermissionString("-rwxr-sr-x"))).toBe(0o2755);
    expect(permissionBitsToMode(parsePermissionString("drwxrwxrwt"))).toBe(0o1777);
    expect(permissionBitsToMode(parsePermissionString("drwxrwxrwT"))).toBe(0o1776);
  });

  it("formats octal without a leading special digit when none is set", () => {
    expect(formatModeOctal(0o644)).toBe("644");
    expect(formatModeOctal(0o755)).toBe("755");
    expect(formatModeOctal(0o4755)).toBe("4755");
    expect(formatModeOctal(0o1777)).toBe("1777");
  });

  it("defaults missing strings to 0644 files and 0755 directories", () => {
    expect(permissionBitsToMode(defaultPermissionBits(false))).toBe(0o644);
    expect(permissionBitsToMode(defaultPermissionBits(true))).toBe(0o755);
  });
});
