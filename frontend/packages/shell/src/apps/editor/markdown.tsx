import { Fragment, type CSSProperties, type ReactNode } from "react";
import { nameToEmoji } from "gemoji";

/**
 * Markdown for the native editor: one parser, three projections.
 *
 * - `MarkdownDocument` renders safe React elements for the preview.
 * - `markdownToHtml` renders the same tree as escaped HTML for the rich
 *   contenteditable surface (the editor shows formatted text, not syntax).
 * - `htmlToMarkdown` serializes the edited DOM back to Markdown on save.
 *
 * Text is always escaped or rendered as React text, so a document can never
 * inject HTML. Unsafe URL schemes are dropped.
 */
export function isMarkdownFile(name: string): boolean {
  return /\.(md|markdown|mdx)$/i.test(name.trim());
}

const SAFE_URL = /^(?:https?:\/\/|mailto:|#|\/|data:image\/)/i;

function safeUrl(raw: string): string | null {
  const url = raw.trim().replace(/"/g, "%22");
  if (!url || url.length > 2048) return null;
  return SAFE_URL.test(url) ? url : null;
}

const SAFE_COLOR = /^(?:#[0-9a-f]{3,8}|rgba?\([\d\s.,%]+\)|hsla?\([\d\s.,%]+\))$/i;
const NAMED_FONT_SIZES: Record<string, string> = {
  "xx-small": "10px", "x-small": "11px", small: "13px", medium: "16px",
  large: "18px", "x-large": "24px", "xx-large": "32px", "xxx-large": "48px"
};
const FONT_TAG_SIZES: Record<string, string> = {
  "1": "12px", "2": "14px", "3": "16px", "4": "18px", "5": "24px", "6": "32px", "7": "48px"
};

/** Only the inline styles the editor itself writes survive a markdown round trip. */
export function safeInlineColor(raw: string | null | undefined): string | null {
  const value = (raw ?? "").trim();
  if (!value || value === "transparent") return null;
  return SAFE_COLOR.test(value) ? value : null;
}

export function inlineFontSize(raw: string | null | undefined): string | null {
  const value = (raw ?? "").trim().toLowerCase();
  if (!value) return null;
  if (NAMED_FONT_SIZES[value]) return NAMED_FONT_SIZES[value]!;
  if (FONT_TAG_SIZES[value]) return FONT_TAG_SIZES[value]!;
  if (/^\d{1,2}px$/.test(value)) {
    const size = Number.parseInt(value, 10);
    return size >= 8 && size <= 96 ? `${size}px` : null;
  }
  return null;
}

export function inlineFontToken(raw: string | null | undefined): MarkdownFont | null {
  const value = (raw ?? "").trim().toLowerCase();
  if (!value) return null;
  if (value === "sans" || value === "serif" || value === "mono" || value === "display") return value;
  if (value.includes("sans")) return "sans";
  if (value.includes("serif") || value.includes("georgia") || value.includes("times")) return "serif";
  if (value.includes("mono") || value.includes("menlo") || value.includes("consolas") || value.includes("courier")) return "mono";
  if (value.includes("display")) return "display";
  return null;
}

function parseInlineStyles(raw: string): InlineStyles {
  const styles: InlineStyles = {};
  for (const declaration of raw.split(";")) {
    const split = declaration.indexOf(":");
    if (split < 0) continue;
    const property = declaration.slice(0, split).trim().toLowerCase();
    const value = declaration.slice(split + 1).trim();
    if (property === "color") {
      const color = safeInlineColor(value);
      if (color) styles.color = color;
    } else if (property === "background-color") {
      const color = safeInlineColor(value);
      if (color) styles.backgroundColor = color;
    } else if (property === "font-size") {
      const size = inlineFontSize(value);
      if (size) styles.fontSize = size;
    } else if (property === "font-family") {
      const font = inlineFontToken(value);
      if (font) styles.font = font;
    }
  }
  return styles;
}

function parseSpanStyles(attributes: string): InlineStyles {
  const styles = parseInlineStyles(/\bstyle="([^"]*)"/i.exec(attributes)?.[1] ?? "");
  const font = inlineFontToken(/\bdata-font="([^"]*)"/i.exec(attributes)?.[1]);
  if (font) styles.font = font;
  return styles;
}

function inlineStyleAttributes(styles: InlineStyles): string {
  const declarations: string[] = [];
  if (styles.color) declarations.push(`color:${styles.color}`);
  if (styles.backgroundColor) declarations.push(`background-color:${styles.backgroundColor}`);
  if (styles.fontSize) declarations.push(`font-size:${styles.fontSize}`);
  const font = styles.font ? ` data-font="${styles.font}"` : "";
  const style = declarations.length ? ` style="${escapeHtml(declarations.join(";"))}"` : "";
  return `${style}${font}`;
}

type Inline =
  | { type: "text"; value: string }
  | { type: "strong"; children: Inline[] }
  | { type: "em"; children: Inline[] }
  | { type: "del"; children: Inline[] }
  | { type: "code"; value: string }
  | { type: "link"; href: string; children: Inline[] }
  | { type: "image"; src: string; alt: string }
  | { type: "styled"; styles: InlineStyles; children: Inline[] };

export type MarkdownFont = "sans" | "serif" | "mono" | "display";
export interface InlineStyles {
  color?: string;
  backgroundColor?: string;
  fontSize?: string;
  font?: MarkdownFont;
}

interface MarkdownList {
  type: "list";
  ordered: boolean;
  start: number;
  items: { children: Inline[]; checked: boolean | null; lists: MarkdownList[] }[];
}

type Block =
  | { type: "heading"; level: number; children: Inline[] }
  | { type: "paragraph"; lines: Inline[][] }
  | { type: "code"; language: string; value: string }
  | MarkdownList
  | { type: "quote"; children: Block[] }
  | { type: "hr" }
  | { type: "table"; header: Inline[][]; rows: Inline[][][] };

const INLINE = /!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)|\[([^\]]+)\]\(([^)\s]+)(?:\s+"[^"]*")?\)|(`[^`]+`)|(\*\*|__)(.+?)\6|~~(.+?)~~|(\*|_)(.+?)\9|:([a-z0-9_+-]+):|\\([\\`*_~[\]<>#!.+:|()-])/g;
const EMOJI = /:([a-z0-9_+-]+):/gi;

/** GitHub release notes use :shortcode: aliases; render the Unicode emoji. */
function emojiText(value: string): string {
  return value.replace(EMOJI, (match, name: string) => nameToEmoji[name.toLowerCase()] ?? match);
}

function text(value: string): Inline {
  return { type: "text", value: emojiText(value) };
}

function parseSpanAt(source: string, start: number): { node: Inline; end: number } | null {
  const lower = source.toLocaleLowerCase();
  if (lower.slice(start, start + 5) !== "<span") return null;
  const openEnd = source.indexOf(">", start);
  if (openEnd < 0) return null;
  const attributes = source.slice(start + 5, openEnd);
  const contentStart = openEnd + 1;
  let depth = 1;
  let index = contentStart;
  while (index < source.length) {
    const nextOpen = lower.indexOf("<span", index);
    const nextClose = lower.indexOf("</span>", index);
    if (nextClose < 0) return null;
    if (nextOpen !== -1 && nextOpen < nextClose) {
      depth += 1;
      index = nextOpen + 5;
      continue;
    }
    depth -= 1;
    if (depth === 0) {
      return {
        node: { type: "styled", styles: parseSpanStyles(attributes), children: parseInline(source.slice(contentStart, nextClose)) },
        end: nextClose + 7
      };
    }
    index = nextClose + 7;
  }
  return null;
}

function parseInline(source: string): Inline[] {
  const nodes: Inline[] = [];
  let cursor = 0;
  const pattern = new RegExp(INLINE.source, "g");
  while (cursor < source.length) {
    const spanAt = source.toLocaleLowerCase().indexOf("<span", cursor);
    pattern.lastIndex = cursor;
    const match = pattern.exec(source);
    if (spanAt !== -1 && (!match || spanAt < match.index)) {
      if (spanAt > cursor) nodes.push(text(source.slice(cursor, spanAt)));
      const parsed = parseSpanAt(source, spanAt);
      if (!parsed) {
        nodes.push(text(source.slice(spanAt, spanAt + 5)));
        cursor = spanAt + 5;
      } else {
        nodes.push(parsed.node);
        cursor = parsed.end;
      }
      continue;
    }
    if (!match) {
      if (cursor < source.length) nodes.push(text(source.slice(cursor)));
      break;
    }
    if (match.index > cursor) nodes.push(text(source.slice(cursor, match.index)));
    if (match[1] !== undefined) {
      const src = safeUrl(match[2] ?? "");
      if (src) nodes.push({ type: "image", src, alt: match[1] });
      else nodes.push(text(match[1]));
    } else if (match[3] !== undefined) {
      const href = safeUrl(match[4] ?? "");
      const children = parseInline(match[3]);
      nodes.push(href ? { type: "link", href, children } : text(match[3]));
    } else if (match[5] !== undefined) {
      nodes.push({ type: "code", value: match[5].slice(1, -1) });
    } else if (match[6] !== undefined) {
      nodes.push({ type: "strong", children: parseInline(match[7] ?? "") });
    } else if (match[8] !== undefined) {
      nodes.push({ type: "del", children: parseInline(match[8]) });
    } else if (match[9] !== undefined) {
      nodes.push({ type: "em", children: parseInline(match[10] ?? "") });
    } else if (match[11] !== undefined) {
      nodes.push({ type: "text", value: nameToEmoji[match[11].toLowerCase()] ?? match[0] });
    } else if (match[12] !== undefined) {
      nodes.push({ type: "text", value: match[12] });
    }
    cursor = match.index + match[0].length;
  }
  return nodes;
}

const LIST_ITEM = /^(\s*)([-*+]|\d+[.)])\s+(.*)$/;
const TASK_ITEM = /^\[([ xX])\]\s+(.*)$/;

function listMarker(line: string) {
  const match = LIST_ITEM.exec(line);
  if (!match) return null;
  const marker = match[2]!;
  return {
    indent: match[1]!.replace(/\t/g, "    ").length,
    ordered: /^\d/.test(marker),
    start: Number.parseInt(marker, 10) || 1,
    content: match[3]!,
  };
}

function readMarkdownList(lines: string[], start: number, depth = 0): { block: MarkdownList; end: number } {
  const first = listMarker(lines[start]!)!;
  const block: MarkdownList = { type: "list", ordered: first.ordered, start: first.start, items: [] };
  let end = start;
  while (end < lines.length) {
    const marker = listMarker(lines[end]!);
    if (!marker || marker.ordered !== block.ordered || marker.indent !== first.indent) break;
    const task = TASK_ITEM.exec(marker.content);
    const item: MarkdownList["items"][number] = {
      children: parseInline(task ? task[2]! : marker.content),
      checked: task ? task[1]!.toLowerCase() === "x" : null,
      lists: [],
    };
    block.items.push(item);
    end += 1;
    while (depth < 24 && end < lines.length) {
      const nested = listMarker(lines[end]!);
      if (!nested || nested.indent <= first.indent) break;
      const result = readMarkdownList(lines, end, depth + 1);
      item.lists.push(result.block);
      end = result.end;
    }
  }
  return { block, end };
}

function splitRow(line: string): string[] {
  return line.trim().replace(/^\|/, "").replace(/\|$/, "").split(/(?<!\\)\|/).map((cell) => cell.trim().replace(/\\\|/g, "|"));
}

function isBlockStart(line: string): boolean {
  return /^\s{0,3}(#{1,6})\s+/.test(line)
    || /^\s{0,3}(```|~~~)/.test(line)
    || /^\s{0,3}>\s?/.test(line)
    || LIST_ITEM.test(line)
    || /^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(line)
    || /^\s*\|.*\|\s*$/.test(line);
}

/** Parses Markdown source into the intermediate block tree. */
export function parseMarkdown(source: string): Block[] {
  const lines = source.replace(/\r\n?/g, "\n").split("\n");
  const blocks: Block[] = [];
  let index = 0;
  while (index < lines.length) {
    const line = lines[index]!;
    if (!line.trim()) { index += 1; continue; }

    const fence = /^\s{0,3}(`{3,}|~{3,})\s*([\w-]*)\s*$/.exec(line);
    if (fence) {
      const marker = fence[1]!;
      const body: string[] = [];
      index += 1;
      while (index < lines.length) {
        const closing = /^ {0,3}(`{3,}|~{3,})\s*$/.exec(lines[index]!);
        if (closing?.[1]?.startsWith(marker)) break;
        body.push(lines[index]!);
        index += 1;
      }
      index += 1;
      blocks.push({ type: "code", language: fence[2] ?? "", value: body.join("\n") });
      continue;
    }

    const heading = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/.exec(line);
    if (heading) {
      blocks.push({ type: "heading", level: heading[1]!.length, children: parseInline(heading[2] ?? "") });
      index += 1;
      continue;
    }

    if (/^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(line)) {
      blocks.push({ type: "hr" });
      index += 1;
      continue;
    }

    if (/^\s{0,3}>\s?/.test(line)) {
      const quote: string[] = [];
      while (index < lines.length && /^\s{0,3}>\s?/.test(lines[index]!)) {
        quote.push(lines[index]!.replace(/^\s{0,3}>\s?/, ""));
        index += 1;
      }
      blocks.push({ type: "quote", children: parseMarkdown(quote.join("\n")) });
      continue;
    }

    if (/^\s*\|.*\|\s*$/.test(line) && index + 1 < lines.length && /^\s*\|?\s*:?-{2,}/.test(lines[index + 1]!)) {
      const header = splitRow(line).map(parseInline);
      index += 2;
      const rows: Inline[][][] = [];
      while (index < lines.length && /^\s*\|.*\|\s*$/.test(lines[index]!)) {
        rows.push(splitRow(lines[index]!).map(parseInline));
        index += 1;
      }
      blocks.push({ type: "table", header, rows });
      continue;
    }

    if (LIST_ITEM.test(line)) {
      const list = readMarkdownList(lines, index);
      blocks.push(list.block);
      index = list.end;
      continue;
    }

    // Consume at least one line so an unsupported marker cannot stall parsing.
    const paragraph: string[] = [];
    do {
      paragraph.push(lines[index]!.replace(/\s{2,}$/, "\u0000"));
      index += 1;
    } while (index < lines.length && lines[index]!.trim() && !isBlockStart(lines[index]!));
    blocks.push({ type: "paragraph", lines: paragraph.join(" ").split("\u0000").map((part) => parseInline(part.trim())) });
  }
  return blocks;
}

function escapeHtml(value: string): string {
  return value.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

function inlineToHtml(nodes: Inline[]): string {
  return nodes.map((node) => {
    switch (node.type) {
      case "text": return escapeHtml(node.value);
      case "strong": return `<strong>${inlineToHtml(node.children)}</strong>`;
      case "em": return `<em>${inlineToHtml(node.children)}</em>`;
      case "del": return `<del>${inlineToHtml(node.children)}</del>`;
      case "code": return `<code>${escapeHtml(node.value)}</code>`;
      case "link": return `<a href="${escapeHtml(node.href)}" rel="noreferrer noopener">${inlineToHtml(node.children)}</a>`;
      case "image": return `<img src="${escapeHtml(node.src)}" alt="${escapeHtml(node.alt)}">`;
      case "styled": return `<span${inlineStyleAttributes(node.styles)}>${inlineToHtml(node.children)}</span>`;
    }
  }).join("");
}

function blocksToHtml(blocks: Block[]): string {
  return blocks.map((block): string => {
    switch (block.type) {
      case "heading": return `<h${block.level}>${inlineToHtml(block.children)}</h${block.level}>`;
      case "paragraph": return `<p>${block.lines.map((line) => inlineToHtml(line)).join("<br>")}</p>`;
      case "code": return `<pre><code${block.language ? ` class="language-${escapeHtml(block.language)}"` : ""}>${escapeHtml(block.value)}</code></pre>`;
      case "list": {
        const items = block.items.map((item) => item.checked === null
          ? `<li>${inlineToHtml(item.children)}${blocksToHtml(item.lists)}</li>`
          : `<li data-task="true"><input type="checkbox"${item.checked ? " checked" : ""}> ${inlineToHtml(item.children)}${blocksToHtml(item.lists)}</li>`).join("");
        return block.ordered ? `<ol${block.start !== 1 ? ` start="${block.start}"` : ""}>${items}</ol>` : `<ul${block.items.some((item) => item.checked !== null) ? ' class="md-tasks"' : ""}>${items}</ul>`;
      }
      case "quote": return `<blockquote>${blocksToHtml(block.children)}</blockquote>`;
      case "hr": return "<hr>";
      case "table": return `<table><thead><tr>${block.header.map((cell) => `<th>${inlineToHtml(cell)}</th>`).join("")}</tr></thead><tbody>${block.rows.map((row) => `<tr>${row.map((cell) => `<td>${inlineToHtml(cell)}</td>`).join("")}</tr>`).join("")}</tbody></table>`;
    }
  }).join("");
}

/** Escaped HTML for the rich contenteditable surface. */
export function markdownToHtml(source: string): string {
  return blocksToHtml(parseMarkdown(source));
}

function inlineToReact(nodes: Inline[], key: string): ReactNode[] {
  return nodes.map((node, index) => {
    const keyFor = `${key}.${index}`;
    switch (node.type) {
      case "text": return <Fragment key={keyFor}>{node.value}</Fragment>;
      case "strong": return <strong key={keyFor}>{inlineToReact(node.children, keyFor)}</strong>;
      case "em": return <em key={keyFor}>{inlineToReact(node.children, keyFor)}</em>;
      case "del": return <del key={keyFor}>{inlineToReact(node.children, keyFor)}</del>;
      case "code": return <code key={keyFor}>{node.value}</code>;
      case "link": return <a key={keyFor} href={node.href} target="_blank" rel="noreferrer noopener">{inlineToReact(node.children, keyFor)}</a>;
      case "image": return <img key={keyFor} src={node.src} alt={node.alt} loading="lazy" />;
      case "styled": {
        const style: CSSProperties = {};
        if (node.styles.color) style.color = node.styles.color;
        if (node.styles.backgroundColor) style.backgroundColor = node.styles.backgroundColor;
        if (node.styles.fontSize) style.fontSize = node.styles.fontSize;
        return <span key={keyFor} data-font={node.styles.font} style={style}>{inlineToReact(node.children, keyFor)}</span>;
      }
    }
  });
}

function blocksToReact(blocks: Block[], key = "md"): ReactNode[] {
  return blocks.map((block, index) => {
    const keyFor = `${key}.${index}`;
    switch (block.type) {
      case "heading": {
        const Tag = `h${block.level}` as "h1" | "h2" | "h3" | "h4" | "h5" | "h6";
        return <Tag key={keyFor}>{inlineToReact(block.children, keyFor)}</Tag>;
      }
      case "paragraph": return <p key={keyFor}>{block.lines.map((line, lineIndex) => (
        <Fragment key={lineIndex}>{inlineToReact(line, `${keyFor}.${lineIndex}`)}{lineIndex < block.lines.length - 1 ? <br /> : null}</Fragment>
      ))}</p>;
      case "code": return <pre key={keyFor}><code className={block.language ? `language-${block.language}` : undefined}>{block.value}</code></pre>;
      case "list": {
        const ListTag = block.ordered ? "ol" : "ul";
        return <ListTag key={keyFor} start={block.ordered ? block.start : undefined} className={block.items.some((item) => item.checked !== null) ? "md-tasks" : undefined}>
          {block.items.map((item, itemIndex) => <li key={itemIndex} className={item.checked !== null ? "md-task" : undefined}>
            {item.checked !== null ? <input type="checkbox" checked={item.checked} readOnly tabIndex={-1} aria-label={item.checked ? "Done" : "Open"} /> : null}
            {inlineToReact(item.children, `${keyFor}.${itemIndex}`)}
            {blocksToReact(item.lists, `${keyFor}.${itemIndex}.nested`)}
          </li>)}
        </ListTag>;
      }
      case "quote": return <blockquote key={keyFor}>{blocksToReact(block.children, keyFor)}</blockquote>;
      case "hr": return <hr key={keyFor} />;
      case "table": return <table key={keyFor}>
        <thead><tr>{block.header.map((cell, cellIndex) => <th key={cellIndex}>{inlineToReact(cell, `${keyFor}.h${cellIndex}`)}</th>)}</tr></thead>
        <tbody>{block.rows.map((row, rowIndex) => <tr key={rowIndex}>{row.map((cell, cellIndex) => <td key={cellIndex}>{inlineToReact(cell, `${keyFor}.${rowIndex}.${cellIndex}`)}</td>)}</tr>)}</tbody>
      </table>;
    }
  });
}

/** Renders Markdown source as safe React elements. */
export function MarkdownDocument({ source, className }: { source: string; className?: string | undefined }) {
  return <div className={className ? `markdown ${className}` : "markdown"}>{blocksToReact(parseMarkdown(source))}</div>;
}

/* ------------------------------------------------------------------------- */
/* DOM → Markdown (save path)                                                */
/* ------------------------------------------------------------------------- */

function inlineFromDom(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) {
    return (node.textContent ?? "").replace(/\u00a0/g, " ")
      .replace(/[\\`*_~[\]<>]/g, "\\$&")
      .replace(/:([a-z0-9_+-]+):/gi, "\\:$1:");
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return "";
  const element = node as HTMLElement;
  const tag = element.tagName.toLowerCase();
  const inner = () => Array.from(element.childNodes).map(inlineFromDom).join("");
  switch (tag) {
    case "strong":
    case "b": return `**${inner()}**`;
    case "em":
    case "i": return `_${inner()}_`;
    case "del":
    case "s":
    case "strike": return `~~${inner()}~~`;
    case "code": return `\`${element.textContent ?? ""}\``;
    case "a": {
      const href = safeUrl(element.getAttribute("href") ?? "");
      const text = inner();
      return href ? `[${text}](${href})` : text;
    }
    case "img": {
      const src = safeUrl(element.getAttribute("src") ?? "");
      return src ? `![${element.getAttribute("alt") ?? ""}](${src})` : "";
    }
    case "br": return "  \n";
    case "input": return "";
    case "span": {
      const style = element.style;
      const bold = /bold|[6-9]00/.test(style.fontWeight);
      const italic = style.fontStyle === "italic";
      const strike = style.textDecoration.includes("line-through");
      let value = inner();
      if (italic) value = `_${value}_`;
      if (bold) value = `**${value}**`;
      if (strike) value = `~~${value}~~`;
      const background = style.backgroundColor && style.backgroundColor !== "rgba(0, 0, 0, 0)"
        ? safeInlineColor(style.backgroundColor)
        : null;
      const custom: InlineStyles = {};
      const color = safeInlineColor(style.color);
      const size = inlineFontSize(style.fontSize);
      const font = inlineFontToken(element.dataset.font) ?? inlineFontToken(style.fontFamily);
      if (color) custom.color = color;
      if (background) custom.backgroundColor = background;
      if (size) custom.fontSize = size;
      if (font) custom.font = font;
      return custom.color || custom.backgroundColor || custom.fontSize || custom.font
        ? `<span${inlineStyleAttributes(custom)}>${value}</span>`
        : value;
    }
    case "font": {
      const custom: InlineStyles = {};
      const color = safeInlineColor(element.getAttribute("color"));
      const size = inlineFontSize(element.getAttribute("size"));
      const font = inlineFontToken(element.getAttribute("face"));
      if (color) custom.color = color;
      if (size) custom.fontSize = size;
      if (font) custom.font = font;
      const value = inner();
      return custom.color || custom.fontSize || custom.font
        ? `<span${inlineStyleAttributes(custom)}>${value}</span>`
        : value;
    }
    default: return inner();
  }
}

function listFromDom(element: HTMLElement, depth: number): string {
  const ordered = element.tagName.toLowerCase() === "ol";
  const lines: string[] = [];
  let index = ordered ? (element as HTMLOListElement).start : 1;
  for (const child of Array.from(element.children)) {
    if (child.tagName.toLowerCase() !== "li") continue;
    const item = child as HTMLElement;
    const checkbox = item.querySelector<HTMLInputElement>(':scope > input[type="checkbox"]');
    const nested = Array.from(item.children).filter((entry) => ["ul", "ol"].includes(entry.tagName.toLowerCase())) as HTMLElement[];
    const content = Array.from(item.childNodes)
      .filter((entry) => !(entry.nodeType === Node.ELEMENT_NODE && ["ul", "ol"].includes((entry as Element).tagName.toLowerCase())))
      .map(inlineFromDom)
      .join("")
      .trim();
    const marker = checkbox ? `- [${checkbox.checked ? "x" : " "}]` : ordered ? `${index}.` : "-";
    lines.push(`${"  ".repeat(depth)}${marker} ${content}`.trimEnd());
    index += 1;
    for (const nestedList of nested) lines.push(listFromDom(nestedList, depth + 1));
  }
  return lines.join("\n");
}

function tableFromDom(element: HTMLElement): string {
  const rows = Array.from(element.querySelectorAll("tr"));
  if (!rows.length) return "";
  // inlineFromDom already escapes backslashes in text nodes, so only raw pipes
  // need the table-cell escape; split/join avoids re-escaping those backslashes.
  const cells = (row: Element) => Array.from(row.querySelectorAll("th,td")).map((cell) => inlineFromDom(cell).split("|").join("\\|").trim());
  const header = cells(rows[0]!);
  const lines = [
    `| ${header.join(" | ")} |`,
    `| ${header.map(() => "---").join(" | ")} |`,
    ...rows.slice(1).map((row) => `| ${cells(row).join(" | ")} |`)
  ];
  return lines.join("\n");
}

function literalParagraph(value: string) {
  return value.trim()
    .replace(/^(#{1,6}|[-+])(?=\s)/gm, "\\$1")
    .replace(/^(\d+)([.)])(?=\s)/gm, "$1\\$2")
    .replace(/^(?=[-|])(?:(?:-\s*){3,}|\|.*\|)$/gm, "\\$&");
}

function blockFromDom(node: Node): string | null {
  if (node.nodeType === Node.TEXT_NODE) return (node.textContent ?? "").trim() || null;
  if (node.nodeType !== Node.ELEMENT_NODE) return null;
  const element = node as HTMLElement;
  const tag = element.tagName.toLowerCase();
  if (element.dataset.task === "true" || element.classList.contains("md-task-line")) {
    const checkbox = element.querySelector<HTMLInputElement>('input[type="checkbox"]');
    return `- [${checkbox?.checked ? "x" : " "}] ${inlineFromDom(element).replace(/^\s+/, "")}`;
  }
  switch (tag) {
    case "h1": case "h2": case "h3": case "h4": case "h5": case "h6":
      return `${"#".repeat(Number(tag.slice(1)))} ${inlineFromDom(element).trim()}`;
    case "p": return literalParagraph(inlineFromDom(element));
    case "div": {
      if (element.querySelector("ul,ol,table,blockquote,pre,h1,h2,h3,h4,h5,h6")) {
        return Array.from(element.childNodes).map(blockFromDom).filter((value): value is string => value !== null).join("\n\n");
      }
      return literalParagraph(inlineFromDom(element));
    }
    case "ul": case "ol": return listFromDom(element, 0);
    case "blockquote": {
      const inner = Array.from(element.childNodes).map(blockFromDom).filter((value): value is string => value !== null).join("\n\n");
      return inner.split("\n").map((line) => `> ${line}`.trimEnd()).join("\n");
    }
    case "pre": {
      const code = element.querySelector("code");
      const language = /language-([\w-]+)/.exec(code?.className ?? "")?.[1] ?? "";
      const value = (code ?? element).innerText ?? element.textContent ?? "";
      const longest = (value.match(/`+/g) ?? []).reduce((max, run) => Math.max(max, run.length), 2);
      const fence = "`".repeat(longest + 1);
      return `${fence}${language}\n${value}\n${fence}`;
    }
    case "hr": return "---";
    case "table": return tableFromDom(element);
    case "br": return null;
    default: return inlineFromDom(element).trim() || null;
  }
}

/** Serializes the rich editor DOM back to Markdown. */
export function htmlToMarkdown(root: HTMLElement): string {
  const blockTags = new Set(["P", "DIV", "H1", "H2", "H3", "H4", "H5", "H6", "UL", "OL", "BLOCKQUOTE", "PRE", "HR", "TABLE"]);
  const blocks: string[] = [];
  let inlineRun = "";
  function flushInline() {
    if (inlineRun.trim()) blocks.push(literalParagraph(inlineRun));
    inlineRun = "";
  }

  for (const node of root.childNodes) {
    // Browsers can create bare text and inline siblings before the first Enter.
    if (node instanceof HTMLElement && blockTags.has(node.tagName)) {
      flushInline();
      const block = blockFromDom(node);
      if (block?.trim()) blocks.push(block);
    } else {
      inlineRun += inlineFromDom(node);
    }
  }
  flushInline();
  return blocks.join("\n\n");
}
