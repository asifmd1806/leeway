// Markdown for replies, reasoning, bookmarks and workbench panels, rendered as React elements: nothing the model or a
// tool writes becomes markup. Links are shown, not followed: a click copies the address, so text from the model can't
// move the window; Open in browser on a link's right-click menu opens it in the browser there is (see openLink). Pictures (`![alt](path)`), and recordings and videos written the same way, show in place when they
// are files in the open session's folders and the Markdown says where it is (MarkdownFiles); pictures from the web
// are never fetched, since an address can carry what the agent read to someone else's server. Code is highlighted in the monochrome scheme (keywords bold, comments italic, strings and numbers a
// step lighter), colored by the palette picked in Settings > Appearance > Code.

import { createContext, memo, useContext, useState, type ReactNode } from "react";
import { ContextMenu } from "radix-ui";
import { Check, Copy, ExternalLink, Image as ImageIcon } from "lucide-react";
import { copyText } from "./format";
import { isAbsolute, joinPath, mediaKind, type MediaKind } from "./media";
import { fileMediaUrl } from "./transport";
import { toast } from "../store/toast";
import { openLink } from "../store/browser";

const KEYWORDS = new Set(
  (
    "abstract and as async await break case catch class const continue def default defer del delete do elif else enum " +
    "except export extends false final finally fn for from func function go if impl import in instanceof interface is " +
    "lambda let loop match mod module mut new nil none None not null or package pass private protected pub public raise " +
    "ref return self Self static struct super switch then this throw throws trait true True False try type typeof unsafe " +
    "use var void where while with yield"
  ).split(" "),
);
const HASH_COMMENTS = new Set([
  "py",
  "python",
  "sh",
  "bash",
  "zsh",
  "fish",
  "shell",
  "console",
  "rb",
  "ruby",
  "yaml",
  "yml",
  "toml",
  "r",
  "perl",
  "pl",
  "make",
  "makefile",
  "dockerfile",
  "conf",
  "ini",
  "nix",
  "ps1",
  "powershell",
  "elixir",
  "ex",
  "exs",
]);
const SLASH_COMMENTS = new Set([
  "js",
  "javascript",
  "mjs",
  "cjs",
  "ts",
  "typescript",
  "jsx",
  "tsx",
  "rs",
  "rust",
  "go",
  "c",
  "h",
  "cpp",
  "c++",
  "cc",
  "hpp",
  "java",
  "kt",
  "kotlin",
  "swift",
  "cs",
  "csharp",
  "scala",
  "dart",
  "php",
  "jsonc",
  "json5",
  "css",
  "scss",
  "less",
  "zig",
  "sol",
  "solidity",
  "groovy",
  "proto",
  "glsl",
  "wgsl",
]);
const DASH_COMMENTS = new Set(["sql", "lua", "hs", "haskell", "elm"]);
const MARKUP = new Set(["html", "xml", "svg", "vue"]);
const DQ = String.raw`"(?:\\.|[^"\\\n])*"`;
const SQ = String.raw`'(?:\\.|[^'\\\n])*'`;
const BQ = String.raw`\x60(?:\\.|[^\x60\\])*\x60`;
const TRIPLE = String.raw`"""[\s\S]*?"""|'{3}[\s\S]*?'{3}`;
const NUMBER = String.raw`\b0x[0-9a-fA-F_]+\b|\b\d[\d_]*(?:\.\d+)?(?:[eE][+-]?\d+)?\b`;

export function highlight(code: string, lang?: string): ReactNode[] {
  const out: ReactNode[] = [];
  const l = (lang || "").toLowerCase();
  if (l === "diff" || l === "patch") {
    code.split("\n").forEach((line, i) => {
      if (i) out.push("\n");
      const cls = /^(\+\+\+|---)/.test(line)
        ? "tok-k"
        : line.startsWith("+")
          ? "tok-add"
          : line.startsWith("-")
            ? "tok-del"
            : line.startsWith("@@")
              ? "tok-hunk"
              : null;
      out.push(
        cls ? (
          <span key={i} className={cls}>
            {line}
          </span>
        ) : (
          line
        ),
      );
    });
    return out;
  }
  const comments: string[] = [];
  if (HASH_COMMENTS.has(l)) comments.push(String.raw`#[^\n]*`);
  if (SLASH_COMMENTS.has(l)) comments.push(String.raw`\/\/[^\n]*`, String.raw`\/\*[\s\S]*?\*\/`);
  if (DASH_COMMENTS.has(l)) comments.push(String.raw`--[^\n]*`);
  if (MARKUP.has(l)) comments.push(String.raw`<!--[\s\S]*?-->`);
  if (!comments.length && l !== "json") return [code];
  const python = l === "py" || l === "python";
  const strings = [python ? TRIPLE : null, DQ, SQ, python || l === "json" ? null : BQ].filter(Boolean).join("|");
  const re = new RegExp(`(${comments.join("|") || "(?!)"})|(${strings})|(${NUMBER})|([A-Za-z_]\\w*)`, "g");
  let last = 0;
  let m: RegExpExecArray | null;
  let k = 0;
  let plain = "";
  const flush = () => {
    if (plain) out.push(plain);
    plain = "";
  };
  while ((m = re.exec(code))) {
    if (m.index > last) plain += code.slice(last, m.index);
    const cls = m[1] ? "tok-c" : m[2] ? "tok-s" : m[3] ? "tok-n" : m[4] && KEYWORDS.has(m[4]) ? "tok-k" : null;
    if (cls) {
      flush();
      out.push(
        <span key={k++} className={cls}>
          {m[0]}
        </span>,
      );
    } else plain += m[0];
    last = re.lastIndex;
  }
  plain += code.slice(last);
  flush();
  return out;
}

export function CodeBlock({ code, lang }: { code: string; lang?: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="code">
      <div className="flex min-h-8 items-center justify-between border-b border-[var(--code-border,var(--border))] py-1 pr-1.5 pl-3.5 font-ui">
        <span className="font-code text-[11.5px] text-text-3">{lang || "text"}</span>
        <button
          type="button"
          className="inline-flex items-center gap-1.5 rounded-sm px-2 py-0.5 text-[12px] font-medium text-text-2 hover:bg-surface-2 hover:text-text"
          onClick={async () => {
            await copyText(code);
            setCopied(true);
            setTimeout(() => setCopied(false), 1500);
          }}
        >
          {copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
      <pre>
        <code>{highlight(code, lang)}</code>
      </pre>
    </div>
  );
}

function Link({ text, href }: { text: string; href: string }) {
  if (!/^(https?:|mailto:)/i.test(href)) return <>{text}</>;
  const copy = async () => {
    await copyText(href);
    toast("Link address copied.");
  };
  const link = (
    <a
      className="link"
      title={`${href}\n(click to copy the address)`}
      tabIndex={0}
      onClick={(e) => {
        e.preventDefault();
        void copy();
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") void copy();
      }}
    >
      {text}
    </a>
  );
  if (!/^https?:/i.test(href)) return link;
  return (
    <ContextMenu.Root>
      <ContextMenu.Trigger asChild>{link}</ContextMenu.Trigger>
      <ContextMenu.Portal>
        <ContextMenu.Content
          collisionPadding={8}
          className="float z-40 flex min-w-[180px] flex-col rounded-md border border-border-strong bg-bg p-[5px] font-ui shadow-pop"
        >
          <LinkItem onSelect={() => void openLink(href)}>
            <ExternalLink /> Open in browser
          </LinkItem>
          <LinkItem onSelect={() => void copy()}>
            <Copy /> Copy link address
          </LinkItem>
        </ContextMenu.Content>
      </ContextMenu.Portal>
    </ContextMenu.Root>
  );
}

function LinkItem({ children, onSelect }: { children: ReactNode; onSelect: () => void }) {
  return (
    <ContextMenu.Item
      onSelect={onSelect}
      className="flex cursor-pointer select-none items-center gap-2 rounded-sm px-2.5 py-[7px] text-[13px] font-[450] text-text outline-none data-[highlighted]:bg-surface-2 [&_svg]:size-4"
    >
      {children}
    </ContextMenu.Item>
  );
}

// Where the Markdown is, for the files it shows: a folder of the open session (`root`, and `dir` inside it, "" for
// the folder itself), or an absolute folder (`dir`), which has to be inside one of the session's folders. `open`
// opens a picture the person clicks, in a tab of the side panel.
export interface MdFiles {
  root: number;
  dir: string;
  open?: (root: number | "abs", path: string) => void;
}
export const MarkdownFiles = createContext<MdFiles | null>(null);

type Target = { url: string; kind: MediaKind; root?: number | "abs"; path?: string } | { web: string } | null;

function target(src: string, files: MdFiles | null): Target {
  src = src.trim();
  if (/^data:image\//i.test(src)) return { url: src, kind: "image" };
  if (/^https?:/i.test(src)) return { web: src };
  let path = src.replace(/^file:\/\/(localhost)?/i, "");
  if (/^[a-z][a-z0-9+.-]*:/i.test(path) && !/^[A-Za-z]:[\\/]/.test(path)) return null;
  path = path.replace(/[?#].*$/, "");
  try {
    path = decodeURIComponent(path);
  } catch {
    // kept as written
  }
  if (!files || !path) return null;
  const full = joinPath(files.dir, path);
  if (full == null) return null;
  const root = isAbsolute(full) ? ("abs" as const) : files.root;
  return { url: fileMediaUrl(root, full), kind: mediaKind(full) || "image", root, path: full };
}

// A picture, recording or video in Markdown; where it can't be shown, its name and where it is.
function MdMedia({ alt, src }: { alt: string; src: string }) {
  const files = useContext(MarkdownFiles);
  const [failed, setFailed] = useState(false);
  const t = target(src, files);
  const name = src.split(/[\\/]/).pop() || src;
  if (!t || failed || "web" in t) {
    return (
      <span className="md-media-missing" title={src}>
        <ImageIcon aria-hidden />
        {t && "web" in t ? <Link text={alt || name} href={t.web} /> : <span>{alt || name}</span>}
      </span>
    );
  }
  if (t.kind === "video")
    return (
      <video
        className="md-video"
        src={t.url}
        controls
        preload="metadata"
        aria-label={alt || name}
        onError={() => setFailed(true)}
      />
    );
  if (t.kind === "audio")
    return (
      <audio
        className="md-audio"
        src={t.url}
        controls
        preload="metadata"
        aria-label={alt || name}
        onError={() => setFailed(true)}
      />
    );
  const open = t.path && t.root != null && files?.open ? () => files.open!(t.root!, t.path!) : undefined;
  return (
    <img
      className={open ? "md-img md-img-open" : "md-img"}
      src={t.url}
      alt={alt}
      title={alt || undefined}
      loading="lazy"
      onError={() => setFailed(true)}
      onClick={open}
    />
  );
}

const INLINE = new RegExp(
  [
    String.raw`(\x60+)([^\x60]|[\s\S]*?[^\x60])\1(?!\x60)`, //            1, 2: code
    String.raw`\*\*(?=\S)([\s\S]*?\S)\*\*`, //                           3: bold
    String.raw`__(?=\S)([\s\S]*?\S)__(?!\w)`, //                         4: bold
    String.raw`~~(?=\S)([\s\S]+?)~~`, //                                 5: struck out
    String.raw`\[([^\]\n]+)\]\(([^)\s]+)(?:\s+"[^"]*")?\)`, //           6, 7: link
    String.raw`\*(?=[^\s*])([^*\n]*?[^\s*])\*(?![\w*])`, //             8: italic
    String.raw`_(?=[^\s_])([^_\n]*?[^\s_])_(?![\w_])`, //               9: italic
    String.raw`(https?:\/\/[^\s<>()\[\]]+[^\s<>()\[\].,;:!?'"])`, //     10: bare address
    String.raw`!\[([^\]\n]*)\]\((?:<([^>\n]+)>|([^)\s]+))(?:\s+"[^"]*")?\)`, // 11, 12/13: picture
  ].join("|"),
  "g",
);

function inline(text: string): ReactNode[] {
  const out: ReactNode[] = [];
  const re = new RegExp(INLINE.source, "g");
  let last = 0;
  let k = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text))) {
    // `_` and `*` inside a word (snake_case, 2*3) are not emphasis.
    const prev = text[m.index - 1] || "";
    if (((m[4] !== undefined || m[9] !== undefined) && /\w/.test(prev)) || (m[8] !== undefined && /[\w*]/.test(prev))) {
      re.lastIndex = m.index + 1;
      continue;
    }
    if (m.index > last) out.push(text.slice(last, m.index));
    const key = k++;
    if (m[1]) out.push(<code key={key}>{/^ .+ $/.test(m[2]) ? m[2].slice(1, -1) : m[2]}</code>);
    else if (m[3] !== undefined) out.push(<strong key={key}>{inline(m[3])}</strong>);
    else if (m[4] !== undefined) out.push(<strong key={key}>{inline(m[4])}</strong>);
    else if (m[5] !== undefined) out.push(<del key={key}>{inline(m[5])}</del>);
    else if (m[6] !== undefined) out.push(<Link key={key} text={m[6]} href={m[7]} />);
    else if (m[8] !== undefined) out.push(<em key={key}>{inline(m[8])}</em>);
    else if (m[9] !== undefined) out.push(<em key={key}>{inline(m[9])}</em>);
    else if (m[10] !== undefined) out.push(<Link key={key} text={m[10]} href={m[10]} />);
    else if (m[11] !== undefined) out.push(<MdMedia key={key} alt={m[11]} src={m[12] ?? m[13]} />);
    last = re.lastIndex;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

// A ``` line with another ` on it is inline code (```npm test```), not a block.
const FENCE = /^ {0,3}(`{3,}(?!.*`)|~{3,})\s*([^\s`]*)/;
const HEADING = /^ {0,3}(#{1,6})\s+(.*?)(?:\s+#+)?\s*$/;
const RULE = /^ {0,3}([-*_])(?:\s*\1){2,}\s*$/;
const QUOTE = /^ {0,3}>/;
const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
const TABLE_SEP = /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/;
const blank = (l: string | undefined) => l === undefined || /^\s*$/.test(l);
const leading = (l: string) => /^\s*/.exec(l)![0].length;

function startsBlock(line: string, next: string | undefined) {
  return (
    FENCE.test(line) ||
    HEADING.test(line) ||
    RULE.test(line) ||
    QUOTE.test(line) ||
    ITEM.test(line) ||
    (line.includes("|") && next !== undefined && TABLE_SEP.test(next))
  );
}

function cells(row: string): string[] {
  const out = [""];
  const s = row.trim().replace(/^\|/, "").replace(/\|$/, "");
  for (let i = 0; i < s.length; i++) {
    if (s[i] === "\\" && s[i + 1] === "|") out[out.length - 1] += s[++i];
    else if (s[i] === "|") out.push("");
    else out[out.length - 1] += s[i];
  }
  return out.map((c) => c.trim());
}

function parseList(lines: string[], i: number, key: number): [ReactNode, number] {
  const first = ITEM.exec(lines[i])!;
  const indent = first[1].length;
  const ordered = /\d/.test(first[2]);
  const start = ordered ? parseInt(first[2], 10) : 1;
  const items: ReactNode[] = [];
  while (i < lines.length) {
    const m = ITEM.exec(lines[i]);
    if (!m || m[1].length !== indent) break;
    const inner = m[1].length + m[2].length + 1;
    const body = [m[3]];
    i++;
    while (i < lines.length) {
      const line = lines[i];
      if (blank(line)) {
        // A blank line ends the item unless what follows is indented under it.
        let j = i;
        while (j < lines.length && blank(lines[j])) j++;
        if (j < lines.length && leading(lines[j]) >= inner) {
          body.push("");
          i++;
          continue;
        }
        break;
      }
      const lead = leading(line);
      if (lead >= inner || (lead > indent && ITEM.test(line))) {
        body.push(line.slice(Math.min(lead, inner)));
        i++;
      } else if (!startsBlock(line, lines[i + 1])) {
        body.push(line.trim()); // the item's text, carried on without indent
        i++;
      } else break;
    }
    // A tight item (no blank line in it) shows its text without paragraph spacing.
    items.push(<li key={items.length}>{blocks(body.join("\n"), !body.includes(""))}</li>);
    // Blank lines between items of the same list.
    let j = i;
    while (j < lines.length && blank(lines[j])) j++;
    const nextItem = ITEM.exec(lines[j] || "");
    if (j > i && nextItem && nextItem[1].length === indent) i = j;
  }
  const list = ordered ? (
    <ol key={key} start={start !== 1 ? start : undefined}>
      {items}
    </ol>
  ) : (
    <ul key={key}>{items}</ul>
  );
  return [list, i];
}

function table(lines: string[], i: number, key: number): ReactNode {
  const align = cells(lines[i + 1]).map((c) =>
    c.endsWith(":") ? (c.startsWith(":") ? "center" : "right") : undefined,
  );
  const row = (text: string, head: boolean, k: number) => (
    <tr key={k}>
      {cells(text).map((c, n) => {
        const style = align[n] ? { textAlign: align[n] as "center" | "right" } : undefined;
        return head ? (
          <th key={n} style={style}>
            {inline(c)}
          </th>
        ) : (
          <td key={n} style={style}>
            {inline(c)}
          </td>
        );
      })}
    </tr>
  );
  const body: ReactNode[] = [];
  for (let j = i + 2; j < lines.length && !blank(lines[j]) && lines[j].includes("|"); j++)
    body.push(row(lines[j], false, j));
  return (
    <div key={key} className="table-wrap">
      <table>
        <thead>{row(lines[i], true, 0)}</thead>
        <tbody>{body}</tbody>
      </table>
    </div>
  );
}

// `tight`: a single paragraph comes back as its inline content (list items without blank lines). `keep`: what someone
// typed, whose paragraphs keep their spaces and extra blank lines (with `.md-keep`, which shows spaces as written).
function blocks(src: string, tight = false, keep = false): ReactNode[] {
  const out: ReactNode[] = [];
  const lines = String(src).replace(/\r\n?/g, "\n").split("\n");
  let i = 0;
  let k = 0;
  while (i < lines.length) {
    const line = lines[i];
    let m: RegExpExecArray | null;
    if (blank(line)) {
      if (keep && out.length && i > 0 && blank(lines[i - 1])) out.push(<br key={k++} />);
      i++;
    } else if ((m = FENCE.exec(line))) {
      const fence = m[1];
      const close = new RegExp(`^ {0,3}\\${fence[0]}{${fence.length},}\\s*$`);
      const body: string[] = [];
      i++;
      while (i < lines.length && !close.test(lines[i])) body.push(lines[i++]);
      i++;
      out.push(<CodeBlock key={k++} code={body.join("\n")} lang={m[2]} />);
    } else if ((m = HEADING.exec(line))) {
      const Tag = `h${m[1].length}` as "h1";
      out.push(<Tag key={k++}>{inline(m[2])}</Tag>);
      i++;
    } else if (RULE.test(line)) {
      out.push(<hr key={k++} />);
      i++;
    } else if (QUOTE.test(line)) {
      const inner: string[] = [];
      while (i < lines.length && !blank(lines[i]) && (QUOTE.test(lines[i]) || !startsBlock(lines[i], lines[i + 1]))) {
        inner.push(lines[i++].replace(/^ {0,3}> ?/, ""));
      }
      out.push(<blockquote key={k++}>{blocks(inner.join("\n"))}</blockquote>);
    } else if (ITEM.test(line)) {
      const [list, next] = parseList(lines, i, k++);
      out.push(list);
      i = next;
    } else if (line.includes("|") && TABLE_SEP.test(lines[i + 1] || "")) {
      out.push(table(lines, i, k++));
      i += 2;
      while (i < lines.length && !blank(lines[i]) && lines[i].includes("|")) i++;
    } else {
      const parts: ReactNode[] = [];
      let first = true;
      while (i < lines.length && !blank(lines[i]) && (first || !startsBlock(lines[i], lines[i + 1]))) {
        if (!first) parts.push(<br key={`br${i}`} />);
        parts.push(...inline(keep ? lines[i].trimEnd() : lines[i].trim()));
        first = false;
        i++;
      }
      out.push(<p key={k++}>{parts}</p>);
    }
  }
  if (tight && out.length >= 1) {
    const [head, ...rest] = out;
    const el = head as { type?: unknown; props?: { children?: ReactNode } };
    if (el && el.type === "p") return [<span key="t">{el.props?.children}</span>, ...rest];
  }
  return out;
}

export const Markdown = memo(function Markdown({
  text,
  className,
  keep,
}: {
  text: string;
  className?: string;
  keep?: boolean;
}) {
  const cls = ["md", keep && "md-keep", className].filter(Boolean).join(" ");
  return <div className={cls}>{blocks(text, false, keep)}</div>;
});

// What you typed: kept as written, with ``` fences shown as code blocks.
export function PlainText({ text }: { text: string }) {
  const out: ReactNode[] = [];
  const re = /```([^\n`]*)\n([\s\S]*?)(?:\n```|$)/g;
  let last = 0;
  let m: RegExpExecArray | null;
  let k = 0;
  while ((m = re.exec(text))) {
    if (m.index > last) out.push(text.slice(last, m.index).replace(/\n$/, ""));
    out.push(
      <div key={k++} className="my-2 whitespace-normal">
        <CodeBlock code={m[2]} lang={m[1].trim()} />
      </div>,
    );
    last = re.lastIndex;
    if (text[last] === "\n") last++;
  }
  if (last < text.length) out.push(text.slice(last));
  return <>{out}</>;
}
