import { describe, expect, it } from "vitest";

import { detectEditorLanguage, languageLabel, supportsVisualEditor, visualKindOf } from "./editorLanguage";

describe("detectEditorLanguage", () => {
  it("treats nginx config paths as nginx", () => {
    expect(detectEditorLanguage("nginx.conf", "/etc/nginx/nginx.conf")).toBe("nginx");
    expect(detectEditorLanguage("default", "/etc/nginx/sites-enabled/default")).toBe("nginx");
    expect(detectEditorLanguage("app.conf", "/etc/nginx/conf.d/app.conf")).toBe("nginx");
    expect(detectEditorLanguage("www.conf", "/opt/www.conf")).toBe("nginx");
  });

  it("maps common source and config extensions", () => {
    expect(detectEditorLanguage("package.json")).toBe("json");
    expect(detectEditorLanguage("app.ts")).toBe("typescript");
    expect(detectEditorLanguage("main.go")).toBe("go");
    expect(detectEditorLanguage("compose.yml")).toBe("yaml");
    expect(detectEditorLanguage(".env")).toBe("ini");
    expect(detectEditorLanguage("Dockerfile")).toBe("dockerfile");
    expect(detectEditorLanguage("run.sh")).toBe("shell");
    expect(detectEditorLanguage("app.log")).toBe("plain");
  });
});

describe("language helpers", () => {
  it("offers visual forms for structured configs and source for the rest", () => {
    expect(supportsVisualEditor("nginx")).toBe(true);
    expect(supportsVisualEditor("json")).toBe(true);
    expect(supportsVisualEditor("yaml")).toBe(true);
    expect(supportsVisualEditor("ini")).toBe(true);
    expect(supportsVisualEditor("shell")).toBe(false);
    expect(visualKindOf("json")).toBe("json");
    expect(visualKindOf("python")).toBeNull();
    expect(languageLabel("nginx")).toBe("Nginx");
    expect(languageLabel("plain")).toBe("纯文本");
  });
});
