import { describe, expect, it } from "vitest";

import { ErrorCode } from "./generated";
import { daemonErrorMessage, toDaemonError } from "./errors";

describe("daemonErrorMessage", () => {
  it("prefers data.reason over a generic message", () => {
    const error = toDaemonError({
      code: ErrorCode.SshFailure,
      message: "remote command failed",
      data: { reason: "process 12 is gone" },
    });
    expect(daemonErrorMessage(error)).toBe("process 12 is gone");
  });

  it("falls back to message when reason is absent", () => {
    const error = toDaemonError({
      code: ErrorCode.NotFound,
      message: "process 12 is gone",
    });
    expect(daemonErrorMessage(error)).toBe("process 12 is gone");
  });
});
