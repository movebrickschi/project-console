/**
 * Translating between a command line and the argument array the daemon takes.
 *
 * Arguments are stored structured so nothing is ever handed to a shell to
 * re-split, which is what keeps a command with a space in it from turning into
 * two. Nobody thinks in argument arrays though — they think in the line they
 * would have typed — so the form lets them write that line and does the
 * splitting here.
 *
 * Quoting is deliberately minimal: a quoted run groups, and that is all there
 * is to it. There is no backslash escape, because on Windows a backslash is a
 * path separator far more often than an escape, and `C:\tools\node.exe`
 * arriving intact matters more than being able to put a quote inside a
 * double-quoted run. The one shape that cannot be written on a single line — a
 * value containing both quote characters — is what `isExactlyOneLine` reports,
 * so the form can point at the structured editor instead of lying.
 */

export interface ParsedCommandLine {
  program: string;
  args: string[];
}

/** Splits a command line into the program and its arguments. */
export function parseCommandLine(line: string): ParsedCommandLine {
  const tokens: string[] = [];
  let token = "";
  let hasToken = false;
  let quote: '"' | "'" | null = null;

  for (const character of line) {
    if (quote !== null) {
      if (character === quote) {
        quote = null;
      } else {
        token += character;
      }
      continue;
    }
    if (character === '"' || character === "'") {
      quote = character;
      // An opening quote starts a token even if it closes immediately, so an
      // intentionally empty argument survives.
      hasToken = true;
      continue;
    }
    if (/\s/u.test(character)) {
      if (hasToken) {
        tokens.push(token);
        token = "";
        hasToken = false;
      }
      continue;
    }
    token += character;
    hasToken = true;
  }
  if (hasToken) {
    tokens.push(token);
  }

  const [program = "", ...args] = tokens;
  return { program, args };
}

/** Renders a program and its arguments as a line that parses back to them. */
export function formatCommandLine(program: string, args: readonly string[]): string {
  const tokens = program === "" ? [...args] : [program, ...args];
  return tokens.map(quoteToken).join(" ");
}

/**
 * The line the operator typed, for shell mode.
 *
 * Unlike {@link formatCommandLine} this does not wrap a multi-word `program`
 * (the whole script) in quotes — those quotes would then be saved as part of
 * the script.
 */
export function formatShellCommandLine(program: string, args: readonly string[]): string {
  if (args.length === 0) {
    return program;
  }
  return [program, ...args].join(" ");
}

/** Whether a typed line uses operators that only a shell will honour. */
export function looksLikeShellScript(line: string): boolean {
  return /(?:^|\s)(?:&&|\|\||\||;|>>?|2>&1)(?:\s|$)/u.test(line);
}

/**
 * Whether the one-line view can represent this command without losing anything.
 *
 * A program-less command with arguments cannot: the first token is always read
 * back as the program.
 */
export function isExactlyOneLine(program: string, args: readonly string[]): boolean {
  const parsed = parseCommandLine(formatCommandLine(program, args));
  return (
    parsed.program === program &&
    parsed.args.length === args.length &&
    parsed.args.every((argument, index) => argument === args[index])
  );
}

function quoteToken(token: string): string {
  if (token === "") {
    return '""';
  }
  if (!/[\s"']/u.test(token)) {
    return token;
  }
  // Single quotes are the only way to carry a double quote through, and vice
  // versa; a token holding both is what `isExactlyOneLine` rejects.
  return token.includes('"') && !token.includes("'") ? `'${token}'` : `"${token}"`;
}
