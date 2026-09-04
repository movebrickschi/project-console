/** In-place find for a live log: keep the surrounding lines, mark the hits. */

export interface TextMatch {
  start: number;
  end: number;
}

export interface HighlightSegment {
  text: string;
  /** Index into the match list, or `null` for ordinary text. */
  matchIndex: number | null;
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** Case-insensitive, non-overlapping matches. The query is treated as literal text. */
export function findTextMatches(text: string, query: string): TextMatch[] {
  const needle = query.trim();
  if (needle === "" || text === "") {
    return [];
  }
  const matches: TextMatch[] = [];
  const pattern = new RegExp(escapeRegExp(needle), "gi");
  let found: RegExpExecArray | null;
  while ((found = pattern.exec(text)) !== null) {
    const length = found[0].length;
    matches.push({ start: found.index, end: found.index + length });
    if (length === 0) {
      pattern.lastIndex += 1;
    }
  }
  return matches;
}

export function highlightSegments(text: string, matches: readonly TextMatch[]): HighlightSegment[] {
  if (matches.length === 0) {
    return [{ text, matchIndex: null }];
  }
  const segments: HighlightSegment[] = [];
  let cursor = 0;
  for (const [index, match] of matches.entries()) {
    if (match.start > cursor) {
      segments.push({ text: text.slice(cursor, match.start), matchIndex: null });
    }
    segments.push({ text: text.slice(match.start, match.end), matchIndex: index });
    cursor = match.end;
  }
  if (cursor < text.length) {
    segments.push({ text: text.slice(cursor), matchIndex: null });
  }
  return segments;
}
