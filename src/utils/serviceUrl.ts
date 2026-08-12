/**
 * Recovers the address a managed service prints for itself.
 *
 * Dev servers and application frameworks announce where they are listening
 * (`Local: http://127.0.0.1:5173/`, `Uvicorn running on http://0.0.0.0:8000`),
 * so the console can offer that address without asking the user to configure
 * it. Only loopback and private-network hosts are accepted: a documentation or
 * release-notes link in the same output is not somewhere the service listens.
 */

import { stripAnsi } from "./ansi";

// Brackets stay inside the match so an IPv6 literal host survives; an unpaired
// closing bracket is trimmed afterwards.
const URL_PATTERN = /https?:\/\/[^\s"'`<>(){},;\u0000-\u001f]+/gi;
/** A bare `host:port`, with the delimiters that must surround it. */
const HOST_PORT_PATTERN =
  /(?:^|[^\w.:/])((?:\d{1,3}(?:\.\d{1,3}){3})|localhost|\[[0-9a-fA-F:]+\]):(\d{2,5})(?![\w.])/g;
/**
 * Wording that means the numbers on this line are where the process listens.
 * Without it a bare `host:port` is far more likely to be the *client* side of
 * an access-log line than the address of the service itself.
 */
const ANNOUNCEMENT_HINT = /port|端口|listen|监听|serving|running on|bound/i;
/** Punctuation that ends the surrounding sentence rather than the address. */
const TRAILING_PUNCTUATION = /[.,;:!?'"]+$/;
/** Wildcard binds are not routable; the console offers the loopback instead. */
const WILDCARD_HOSTS = new Set(["0.0.0.0", "::", "[::]", "[::0]"]);
const LOOPBACK_HOSTS = new Set(["localhost", "::1", "[::1]"]);

function isPrivateIpv4(host: string): boolean {
  const parts = host.split(".");
  if (parts.length !== 4) {
    return false;
  }
  const octets = parts.map((part) => (/^\d{1,3}$/.test(part) ? Number(part) : Number.NaN));
  if (octets.some((octet) => Number.isNaN(octet) || octet > 255)) {
    return false;
  }
  const [first = 0, second = 0] = octets;
  if (first === 127 || first === 10) {
    return true;
  }
  if (first === 192 && second === 168) {
    return true;
  }
  return first === 172 && second >= 16 && second <= 31;
}

/** True when `host` is somewhere this machine could actually be listening. */
function isLocalHost(host: string): boolean {
  const lowered = host.toLocaleLowerCase();
  return (
    LOOPBACK_HOSTS.has(lowered) ||
    WILDCARD_HOSTS.has(lowered) ||
    isPrivateIpv4(lowered) ||
    lowered.endsWith(".localhost")
  );
}

/** Drops closing brackets that belong to the surrounding text, not the host. */
function trimUnpairedBrackets(candidate: string): string {
  let trimmed = candidate;
  while (
    trimmed.endsWith("]") &&
    trimmed.split("[").length <= trimmed.split("]").length - 1
  ) {
    trimmed = trimmed.slice(0, -1);
  }
  return trimmed;
}

function normalize(candidate: string): string | null {
  let parsed: URL;
  try {
    parsed = new URL(candidate);
  } catch {
    return null;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return null;
  }
  if (!isLocalHost(parsed.hostname)) {
    return null;
  }
  if (WILDCARD_HOSTS.has(parsed.hostname.toLocaleLowerCase())) {
    parsed.hostname = "127.0.0.1";
  }
  return parsed.toString();
}

function urlsInLine(line: string): string[] {
  const found: string[] = [];
  for (const match of line.matchAll(URL_PATTERN)) {
    const candidate = trimUnpairedBrackets(match[0]).replace(TRAILING_PUNCTUATION, "");
    const url = normalize(candidate);
    if (url !== null) {
      found.push(url);
    }
  }
  if (found.length > 0 || !ANNOUNCEMENT_HINT.test(line)) {
    return found;
  }
  // Nothing printed a full address, but this line says where it is listening.
  for (const match of line.matchAll(HOST_PORT_PATTERN)) {
    const url = normalize(`http://${match[1]}:${match[2]}`);
    if (url !== null) {
      found.push(url);
    }
  }
  return found;
}

/**
 * Returns every distinct service address announced across `lines`, in the order
 * they were printed. Lines may still carry ANSI styling.
 */
export function extractServiceUrls(lines: readonly string[]): string[] {
  const found: string[] = [];
  const seen = new Set<string>();
  for (const line of lines) {
    for (const url of urlsInLine(stripAnsi(line))) {
      if (!seen.has(url)) {
        seen.add(url);
        found.push(url);
      }
    }
  }
  return found;
}
