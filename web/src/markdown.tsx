import { For, createMemo, type Element as SolidElement } from "solid-js";

type InlineNode =
  | { type: "text"; value: string }
  | { type: "code"; value: string }
  | { type: "strong"; children: InlineNode[] }
  | { type: "em"; children: InlineNode[] }
  | { type: "del"; children: InlineNode[] }
  | { type: "link"; href: string; children: InlineNode[] };

type BlockNode =
  | { type: "heading"; level: 1 | 2 | 3 | 4 | 5 | 6; children: InlineNode[] }
  | { type: "paragraph"; children: InlineNode[] }
  | { type: "code"; lang: string; value: string }
  | { type: "blockquote"; blocks: BlockNode[] }
  | { type: "list"; ordered: boolean; items: InlineNode[][] }
  | { type: "hr" };

function sanitizeLinkUrl(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return null;
  }
  try {
    const parsed = new URL(trimmed);
    if (
      parsed.protocol === "http:" ||
      parsed.protocol === "https:" ||
      parsed.protocol === "mailto:"
    ) {
      return parsed.href;
    }
    return null;
  } catch {
    return null;
  }
}

const INLINE_PATTERN =
  /(`[^`]+`)|(\[([^\]]+)\]\(([^)\s]+(?:\s+"[^"]*")?)\))|(\*\*([^*]+)\*\*)|((?<!\w)__([^_\n]+)__(?!\w))|(~~([^~]+)~~)|(\*([^*\n]+)\*)|((?<!\w)_([^_\n]+)_(?!\w))/g;

function parseInline(text: string): InlineNode[] {
  const nodes: InlineNode[] = [];
  let cursor = 0;

  INLINE_PATTERN.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = INLINE_PATTERN.exec(text)) !== null) {
    if (match.index > cursor) {
      nodes.push({ type: "text", value: text.slice(cursor, match.index) });
    }

    if (match[1]) {
      nodes.push({ type: "code", value: match[1].slice(1, -1) });
    } else if (match[2]) {
      const label = match[3];
      const rawTarget = match[4].replace(/\s+"[^"]*"$/, "");
      const safeHref = sanitizeLinkUrl(rawTarget);
      if (safeHref) {
        nodes.push({ type: "link", href: safeHref, children: parseInline(label) });
      } else {
        nodes.push({ type: "text", value: label });
      }
    } else if (match[5]) {
      nodes.push({ type: "strong", children: parseInline(match[6]) });
    } else if (match[7]) {
      nodes.push({ type: "strong", children: parseInline(match[8]) });
    } else if (match[9]) {
      nodes.push({ type: "del", children: parseInline(match[10]) });
    } else if (match[11]) {
      nodes.push({ type: "em", children: parseInline(match[12]) });
    } else if (match[13]) {
      nodes.push({ type: "em", children: parseInline(match[14]) });
    }

    cursor = match.index + match[0].length;
  }

  if (cursor < text.length) {
    nodes.push({ type: "text", value: text.slice(cursor) });
  }
  return nodes;
}

function isHorizontalRule(line: string): boolean {
  return /^\s{0,3}(?:(\*\s*){3,}|(-\s*){3,}|(_\s*){3,})$/.test(line);
}

function isBlockStart(line: string): boolean {
  return (
    /^\s{0,3}```/.test(line) ||
    /^\s{0,3}#{1,6}\s+/.test(line) ||
    /^\s{0,3}>\s?/.test(line) ||
    /^\s{0,3}[-*+]\s+/.test(line) ||
    /^\s{0,3}\d+\.\s+/.test(line) ||
    isHorizontalRule(line)
  );
}

function parseBlocks(markdown: string): BlockNode[] {
  const lines = markdown.replace(/\r\n?/g, "\n").split("\n");
  const blocks: BlockNode[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    if (line.trim().length === 0) {
      i += 1;
      continue;
    }

    const fenceMatch = line.match(/^\s{0,3}```([\w-]*)\s*$/);
    if (fenceMatch) {
      const lang = fenceMatch[1] ?? "";
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !/^\s{0,3}```\s*$/.test(lines[i])) {
        codeLines.push(lines[i]);
        i += 1;
      }
      if (i < lines.length) {
        i += 1;
      }
      blocks.push({ type: "code", lang, value: codeLines.join("\n") });
      continue;
    }

    const headingMatch = line.match(/^\s{0,3}(#{1,6})\s+(.*)$/);
    if (headingMatch) {
      const level = headingMatch[1].length as 1 | 2 | 3 | 4 | 5 | 6;
      const content = headingMatch[2].replace(/\s+#+\s*$/, "");
      blocks.push({ type: "heading", level, children: parseInline(content) });
      i += 1;
      continue;
    }

    if (isHorizontalRule(line)) {
      blocks.push({ type: "hr" });
      i += 1;
      continue;
    }

    if (/^\s{0,3}>\s?/.test(line)) {
      const quoteLines: string[] = [];
      while (i < lines.length && /^\s{0,3}>\s?/.test(lines[i])) {
        quoteLines.push(lines[i].replace(/^\s{0,3}>\s?/, ""));
        i += 1;
      }
      blocks.push({ type: "blockquote", blocks: parseBlocks(quoteLines.join("\n")) });
      continue;
    }

    if (/^\s{0,3}[-*+]\s+/.test(line)) {
      const items: InlineNode[][] = [];
      while (i < lines.length && /^\s{0,3}[-*+]\s+/.test(lines[i])) {
        items.push(parseInline(lines[i].replace(/^\s{0,3}[-*+]\s+/, "")));
        i += 1;
      }
      blocks.push({ type: "list", ordered: false, items });
      continue;
    }

    if (/^\s{0,3}\d+\.\s+/.test(line)) {
      const items: InlineNode[][] = [];
      while (i < lines.length && /^\s{0,3}\d+\.\s+/.test(lines[i])) {
        items.push(parseInline(lines[i].replace(/^\s{0,3}\d+\.\s+/, "")));
        i += 1;
      }
      blocks.push({ type: "list", ordered: true, items });
      continue;
    }

    const paragraphLines: string[] = [line.trim()];
    i += 1;
    while (
      i < lines.length &&
      lines[i].trim().length > 0 &&
      !isBlockStart(lines[i])
    ) {
      paragraphLines.push(lines[i].trim());
      i += 1;
    }
    blocks.push({
      type: "paragraph",
      children: parseInline(paragraphLines.join(" ")),
    });
  }

  return blocks;
}

function renderInlineNode(node: InlineNode): SolidElement {
  switch (node.type) {
    case "text":
      return node.value;
    case "code":
      return <code class="md-inline-code">{node.value}</code>;
    case "strong":
      return <strong>{renderInlineNodes(node.children)}</strong>;
    case "em":
      return <em>{renderInlineNodes(node.children)}</em>;
    case "del":
      return <del>{renderInlineNodes(node.children)}</del>;
    case "link": {
      const isMailto = node.href.startsWith("mailto:");
      return (
        <a
          href={node.href}
          target={isMailto ? undefined : "_blank"}
          rel={isMailto ? undefined : "noopener noreferrer"}
        >
          {renderInlineNodes(node.children)}
        </a>
      );
    }
  }
}

function renderInlineNodes(nodes: InlineNode[]): SolidElement {
  return <For each={nodes}>{(node) => renderInlineNode(node)}</For>;
}

function renderHeading(level: 1 | 2 | 3 | 4 | 5 | 6, children: InlineNode[]): SolidElement {
  switch (level) {
    case 1:
      return <h1>{renderInlineNodes(children)}</h1>;
    case 2:
      return <h2>{renderInlineNodes(children)}</h2>;
    case 3:
      return <h3>{renderInlineNodes(children)}</h3>;
    case 4:
      return <h4>{renderInlineNodes(children)}</h4>;
    case 5:
      return <h5>{renderInlineNodes(children)}</h5>;
    case 6:
      return <h6>{renderInlineNodes(children)}</h6>;
  }
}

function renderBlock(block: BlockNode): SolidElement {
  switch (block.type) {
    case "heading":
      return renderHeading(block.level, block.children);
    case "paragraph":
      return <p>{renderInlineNodes(block.children)}</p>;
    case "code":
      return (
        <div class="md-code-block">
          {block.lang ? <div class="md-code-lang">{block.lang}</div> : null}
          <pre>
            <code>{block.value}</code>
          </pre>
        </div>
      );
    case "blockquote":
      return <blockquote>{renderBlocks(block.blocks)}</blockquote>;
    case "list":
      return block.ordered ? (
        <ol>
          <For each={block.items}>{(item) => <li>{renderInlineNodes(item)}</li>}</For>
        </ol>
      ) : (
        <ul>
          <For each={block.items}>{(item) => <li>{renderInlineNodes(item)}</li>}</For>
        </ul>
      );
    case "hr":
      return <hr />;
  }
}

function renderBlocks(blocks: BlockNode[]): SolidElement {
  return <For each={blocks}>{(block) => renderBlock(block)}</For>;
}

export function MarkdownPreview(props: { content: string }) {
  const blocks = createMemo(() => parseBlocks(props.content));

  return <div class="md-preview">{renderBlocks(blocks())}</div>;
}
