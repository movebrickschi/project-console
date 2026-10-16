export interface CommandToken {
  start: number;
  end: number;
  text: string;
}

/** Splits a command line into whitespace-separated fields, respecting quotes. */
export function tokenizeCommand(command: string): CommandToken[] {
  const tokens: CommandToken[] = [];
  let start = -1;
  let quote: "'" | '"' | null = null;
  for (let index = 0; index <= command.length; index += 1) {
    const ch = command[index] ?? " ";
    const isEnd = index === command.length;
    const isSpace = !isEnd && quote === null && /\s/.test(ch);
    // A quote can open mid-token too (`--name="a b"`); it still keeps the
    // spaces inside it from splitting the field.
    if (quote === null && (ch === "'" || ch === '"') && !isEnd) {
      quote = ch;
      if (start < 0) {
        start = index;
      }
      continue;
    }
    if (quote !== null && ch === quote) {
      quote = null;
      continue;
    }
    if (isSpace || isEnd) {
      if (start >= 0) {
        tokens.push({ start, end: index, text: command.slice(start, index) });
        start = -1;
      }
      continue;
    }
    if (start < 0) {
      start = index;
    }
  }
  return tokens;
}

export function replaceToken(command: string, token: CommandToken, next: string): string {
  return `${command.slice(0, token.start)}${next}${command.slice(token.end)}`;
}
