import type { DaemonError } from "../api/errors";

/**
 * Shows a DingTalk robot URL without giving the access token away: anyone
 * holding the full token can post into the group.
 */
export function maskWebhook(url: string): string {
  const marker = "access_token=";
  const start = url.indexOf(marker);
  if (start === -1) {
    return url;
  }
  const tokenStart = start + marker.length;
  const tokenEnd = url.indexOf("&", tokenStart);
  const token = url.slice(tokenStart, tokenEnd === -1 ? undefined : tokenEnd);
  const shown = token.length > 8 ? `${token.slice(0, 4)}…${token.slice(-4)}` : "…";
  return `${url.slice(0, tokenStart)}${shown}${tokenEnd === -1 ? "" : url.slice(tokenEnd)}`;
}

/**
 * Turns the daemon's "still used by N process alert(s)" refusal into the
 * sentence the operator needs: which processes to switch off first.
 */
export function channelInUseMessage(error: DaemonError): string {
  const data = error.data;
  if (data !== null && typeof data === "object") {
    const watches = (data as Record<string, unknown>)["watches"];
    if (Array.isArray(watches) && watches.length > 0) {
      const labels = watches.filter((item): item is string => typeof item === "string");
      return `还有 ${labels.length} 个进程告警在用这个渠道（${labels.join("、")}），先在进程详情里关掉它们。`;
    }
  }
  return error.message;
}
