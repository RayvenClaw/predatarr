import type { ReactNode } from "react";
import s from "./WhatsNew.module.css";

/**
 * The Markdown of release notes: headings, lists, paragraphs, code, bold, italics and links.
 * Everything else shows as it is written. It builds elements, never HTML, so nothing in a note can
 * become markup, and a link opens only when it is https.
 */
export function Markdown({ text, base }: { text: string; base: string }) {
  return (
    <div className={s.text}>{blocks(text.replace(/<!--[\s\S]*?-->/g, "").split("\n"), base)}</div>
  );
}

const HEADING = /^#{1,6}\s+(.*?)\s*#*$/;
const ITEM = /^(\s*)([-*+]|\d{1,3}[.)])\s+(.*)$/;
const FENCE = /^\s*```/;

function blocks(lines: string[], base: string): ReactNode[] {
  const out: ReactNode[] = [];
  let i = 0;
  const line = () => lines[i] ?? "";
  while (i < lines.length) {
    const key = i;
    if (!line().trim()) {
      i++;
      continue;
    }
    if (FENCE.test(line())) {
      const code: string[] = [];
      for (i++; i < lines.length && !FENCE.test(line()); i++) code.push(line());
      i++;
      out.push(
        <pre key={key}>
          <code>{code.join("\n")}</code>
        </pre>,
      );
      continue;
    }
    const heading = HEADING.exec(line());
    if (heading) {
      i++;
      // One level below the version's own heading, whichever the notes start with.
      out.push(<h4 key={key}>{inline(heading[1] ?? "", base)}</h4>);
      continue;
    }
    const first = ITEM.exec(line());
    if (first) {
      const indent = first[1]?.length ?? 0;
      const ordered = /\d/.test(first[2] ?? "");
      const items: ReactNode[] = [];
      while (i < lines.length) {
        const item = ITEM.exec(line());
        if (!item || (item[1]?.length ?? 0) > indent || /\d/.test(item[2] ?? "") !== ordered) break;
        const at = i++;
        const inside = [item[3] ?? ""];
        // What belongs to the item: indented lines, and the rest of its paragraph.
        while (i < lines.length) {
          const blank = !line().trim();
          const deeper = line().search(/\S/) > indent;
          if (blank ? (lines[i + 1] ?? "").search(/\S/) <= indent : !deeper) {
            if (blank || ITEM.test(line()) || HEADING.test(line()) || !lines[i - 1]?.trim()) break;
          }
          inside.push(line().replace(new RegExp(`^\\s{0,${indent + 2}}`), ""));
          i++;
        }
        items.push(<li key={at}>{tight(inside, base)}</li>);
        // A blank line between two items does not end the list.
        let next = i;
        while (next < lines.length && !lines[next]?.trim()) next++;
        if (ITEM.test(lines[next] ?? "")) i = next;
      }
      out.push(ordered ? <ol key={key}>{items}</ol> : <ul key={key}>{items}</ul>);
      continue;
    }
    out.push(<p key={key}>{inline(paragraph(), base)}</p>);
  }
  return out;

  /** The lines from here to the next blank one, heading, list or code, as one. */
  function paragraph() {
    const words: string[] = [];
    do words.push((lines[i++] ?? "").trim());
    while (
      i < lines.length &&
      line().trim() &&
      ![HEADING, ITEM, FENCE].some((r) => r.test(line()))
    );
    return words.join(" ");
  }
}

/** An item's content, its first paragraph without a `<p>` of its own. */
function tight(lines: string[], base: string): ReactNode[] {
  const end = lines.findIndex((l, i) => i > 0 && (!l.trim() || ITEM.test(l) || FENCE.test(l)));
  const head = end < 0 ? lines : lines.slice(0, end);
  const rest = end < 0 ? [] : lines.slice(end);
  return [...inline(head.map((l) => l.trim()).join(" "), base), ...blocks(rest, base)];
}

// In turn: code, a link (or picture, as a link), bold, italics, a bare address. A lone star, as in
// "the *arr", opens nothing: italics hold no other star and end right after a letter.
const INLINE =
  /`([^`]+)`|!?\[((?:[^[\]]|\[[^\]]*\])*)\]\(([^()\s]+)[^()]*\)|\*\*(?!\s)(.+?)(?<!\s)\*\*|(?<!\w)\*(?![\s*])([^*]+?)(?<![\s*])\*(?!\w)|(https:\/\/[^\s<>()]*[^\s<>().,;:!?'"])/g;

function inline(text: string, base: string): ReactNode[] {
  const out: ReactNode[] = [];
  let end = 0;
  for (const m of text.matchAll(INLINE)) {
    if (m.index > end) out.push(text.slice(end, m.index));
    end = m.index + m[0].length;
    const key = `${m.index}`;
    const [, code, label, href, bold, italic, bare] = m;
    if (code !== undefined) out.push(<code key={key}>{code}</code>);
    else if (href !== undefined) {
      const to = address(href, base);
      const words = inline(label || href, base);
      out.push(to ? link(key, to, words) : <span key={key}>{words}</span>);
    } else if (bold !== undefined) out.push(<strong key={key}>{inline(bold, base)}</strong>);
    else if (italic !== undefined) out.push(<em key={key}>{inline(italic, base)}</em>);
    else if (bare !== undefined) out.push(link(key, bare, bare));
  }
  if (end < text.length) out.push(text.slice(end));
  return out;
}

const link = (key: string, to: string, words: ReactNode) => (
  <a key={key} href={to} target="_blank" rel="noopener noreferrer">
    {words}
  </a>
);

/** Where a link leads: https only; one without a host is a file of the repository. */
function address(href: string, base: string): string | null {
  try {
    const url = new URL(href, base);
    return url.protocol === "https:" ? url.href : null;
  } catch {
    return null;
  }
}
