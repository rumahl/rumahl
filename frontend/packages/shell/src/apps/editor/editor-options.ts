export type MarkdownView = "edit" | "source" | "split" | "preview";

export interface EditorOptions {
  markdownView: MarkdownView;
  lineNumbers: boolean;
  wrap: boolean;
  spellCheck: boolean;
}

export const EDITOR_OPTIONS_KEY = "rumahl.editor.options";
export const EDITOR_OPTIONS_CHANGED = "rumahl:editor-options-changed";
const defaults: EditorOptions = { markdownView: "edit", lineNumbers: true, wrap: true, spellCheck: false };

export function readEditorOptions(fallback: EditorOptions = defaults): EditorOptions {
  try {
    const value = JSON.parse(localStorage.getItem(EDITOR_OPTIONS_KEY) ?? "null");
    if (value === null || typeof value !== "object") return fallback;
    return {
      markdownView: value.markdownView === "edit" || value.markdownView === "source" ||
        value.markdownView === "split" || value.markdownView === "preview" ? value.markdownView : fallback.markdownView,
      lineNumbers: typeof value.lineNumbers === "boolean" ? value.lineNumbers : fallback.lineNumbers,
      wrap: typeof value.wrap === "boolean" ? value.wrap : fallback.wrap,
      spellCheck: typeof value.spellCheck === "boolean" ? value.spellCheck : fallback.spellCheck,
    };
  } catch {
    return fallback;
  }
}

export function storeEditorOptions(options: EditorOptions) {
  try {
    localStorage.setItem(EDITOR_OPTIONS_KEY, JSON.stringify(options));
  } catch {
    // Open tabs can still use the options when storage is unavailable.
  }
  window.dispatchEvent(new CustomEvent(EDITOR_OPTIONS_CHANGED, { detail: options }));
}
