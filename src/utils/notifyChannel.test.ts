import { describe, expect, it } from "vitest";

import { channelInUseMessage, maskWebhook } from "./notifyChannel";

describe("maskWebhook", () => {
  it("keeps only the edges of the access token", () => {
    expect(
      maskWebhook("https://oapi.dingtalk.com/robot/send?access_token=abcdef0123456789"),
    ).toBe("https://oapi.dingtalk.com/robot/send?access_token=abcd…6789");
  });

  it("hides a short token entirely and leaves other parameters alone", () => {
    expect(maskWebhook("https://oapi.dingtalk.com/robot/send?access_token=abc&x=1")).toBe(
      "https://oapi.dingtalk.com/robot/send?access_token=…&x=1",
    );
  });

  it("returns a URL without a token unchanged", () => {
    expect(maskWebhook("https://oapi.dingtalk.com/robot/send")).toBe(
      "https://oapi.dingtalk.com/robot/send",
    );
  });
});

describe("channelInUseMessage", () => {
  it("names the watches that block the delete", () => {
    expect(
      channelInUseMessage({
        code: -32022,
        message: "still used by 2 process alert(s): Nginx、Java",
        data: { field: "channelId", watches: ["Nginx", "Java"] },
      }),
    ).toBe("还有 2 个进程告警在用这个渠道（Nginx、Java），先在进程详情里关掉它们。");
  });

  it("falls back to the daemon message for any other failure", () => {
    expect(channelInUseMessage({ code: -32000, message: "storage failed" })).toBe(
      "storage failed",
    );
  });
});
