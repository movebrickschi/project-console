/**
 * 在线编辑器按文件名/路径猜测语言。
 *
 * `.conf` 默认当 Nginx 高亮：这个控制台主要对着远程主机上的服务配置，
 * 比通用 IDE 更偏运维。可视化表单给 Nginx / JSON / YAML / INI·环境变量；
 * 其它文本走源码编辑器，同样能在线改和保存。
 */

export type EditorLanguage =
  | "nginx"
  | "json"
  | "javascript"
  | "typescript"
  | "html"
  | "css"
  | "xml"
  | "markdown"
  | "yaml"
  | "python"
  | "sql"
  | "php"
  | "rust"
  | "go"
  | "shell"
  | "powershell"
  | "toml"
  | "ini"
  | "dockerfile"
  | "plain";

function baseName(fileName: string): string {
  const normalized = fileName.replace(/\\/g, "/");
  const index = normalized.lastIndexOf("/");
  return index >= 0 ? normalized.slice(index + 1) : normalized;
}

function extensionOf(name: string): string {
  if (name.startsWith(".") && name.lastIndexOf(".") === 0) {
    return name.slice(1);
  }
  const index = name.lastIndexOf(".");
  return index > 0 ? name.slice(index + 1) : "";
}

export function detectEditorLanguage(fileName: string, filePath = ""): EditorLanguage {
  const name = baseName(fileName).toLowerCase();
  const path = filePath.replace(/\\/g, "/").toLowerCase();

  if (name === "dockerfile" || name.startsWith("dockerfile.")) {
    return "dockerfile";
  }
  if (name === "nginx.conf" || name.endsWith(".nginx")) {
    return "nginx";
  }
  if (
    name === "default" &&
    (path.includes("/sites-available/") || path.includes("/sites-enabled/") || path.includes("/nginx/"))
  ) {
    return "nginx";
  }
  if (path.includes("/nginx/") && (name.endsWith(".conf") || name === "default")) {
    return "nginx";
  }
  if (name === ".env" || name.startsWith(".env.")) {
    return "ini";
  }
  if (name === "cmakelists.txt") {
    return "plain";
  }

  const ext = extensionOf(name);
  switch (ext) {
    case "conf":
    case "nginx":
      return "nginx";
    case "json":
    case "jsonc":
      return "json";
    case "js":
    case "mjs":
    case "cjs":
    case "jsx":
      return "javascript";
    case "ts":
    case "mts":
    case "cts":
    case "tsx":
      return "typescript";
    case "html":
    case "htm":
    case "vue":
      return "html";
    case "css":
    case "scss":
    case "less":
      return "css";
    case "xml":
    case "svg":
    case "plist":
      return "xml";
    case "md":
    case "markdown":
      return "markdown";
    case "yml":
    case "yaml":
      return "yaml";
    case "py":
    case "pyw":
      return "python";
    case "sql":
      return "sql";
    case "php":
      return "php";
    case "rs":
      return "rust";
    case "go":
      return "go";
    case "sh":
    case "bash":
    case "zsh":
    case "ksh":
      return "shell";
    case "ps1":
    case "psm1":
    case "psd1":
      return "powershell";
    case "toml":
      return "toml";
    case "ini":
    case "properties":
    case "env":
      return "ini";
    case "dockerfile":
      return "dockerfile";
    default:
      return "plain";
  }
}

export function languageLabel(language: EditorLanguage): string {
  switch (language) {
    case "nginx":
      return "Nginx";
    case "json":
      return "JSON";
    case "javascript":
      return "JavaScript";
    case "typescript":
      return "TypeScript";
    case "html":
      return "HTML";
    case "css":
      return "CSS";
    case "xml":
      return "XML";
    case "markdown":
      return "Markdown";
    case "yaml":
      return "YAML";
    case "python":
      return "Python";
    case "sql":
      return "SQL";
    case "php":
      return "PHP";
    case "rust":
      return "Rust";
    case "go":
      return "Go";
    case "shell":
      return "Shell";
    case "powershell":
      return "PowerShell";
    case "toml":
      return "TOML";
    case "ini":
      return "INI";
    case "dockerfile":
      return "Dockerfile";
    case "plain":
      return "纯文本";
  }
}

export type VisualKind = "nginx" | "json" | "yaml" | "ini";

export function visualKindOf(language: EditorLanguage): VisualKind | null {
  if (language === "nginx" || language === "json" || language === "yaml" || language === "ini") {
    return language;
  }
  return null;
}

export function supportsVisualEditor(language: EditorLanguage): boolean {
  return visualKindOf(language) !== null;
}
