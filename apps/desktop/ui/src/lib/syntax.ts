// Syntax highlighting for the file editor, written for it: a small scanner per language that works one line at a
// time and carries a state from line to line (inside a block comment, a long string or a fenced code block), so the
// editor can highlight only the lines on screen and redo only the lines that changed. It colours four things, as the
// chat's code blocks do: keywords (and keys in data files), comments, strings and numbers, with the tok-* classes the
// code palettes in index.css style (Settings > Appearance > Code).

export type Cls = "tok-k" | "tok-c" | "tok-s" | "tok-n" | null;
export type Tok = [text: string, cls: Cls];

// Where a line starts: outside everything, or inside a block comment, a string or a fenced code block.
export type State =
  null | { in: "c"; close: string } | { in: "s"; close: string; esc: boolean } | { in: "fence"; close: string };

interface Str {
  open: string;
  close: string;
  esc: boolean; // a backslash escapes the next character
  multi: boolean; // may run over several lines
}

export interface Lang {
  name: string;
  line: string[]; // line comment starts
  block: [string, string][]; // block comment open and close
  strings: Str[]; // longest open first
  keywords: Set<string>;
  charQuote?: boolean; // ' starts a string only as a one-character literal ('a', '\n'): Rust lifetimes stay plain
  keyBefore?: RegExp; // a key at the start of a line (YAML, TOML, INI): coloured as a keyword
  jsonKeys?: boolean; // a string followed by a colon is a key
  tags?: boolean; // HTML and XML tag names are keywords
  vars?: boolean; // shell $NAME and ${NAME} are coloured as numbers
  markdown?: boolean;
  section?: boolean; // a [section] line (TOML, INI)
  at?: boolean; // CSS @rules
}

const words = (s: string) => new Set(s.split(/\s+/).filter(Boolean));

const C_KEYWORDS =
  "auto break case char const continue default do double else enum extern float for goto if inline int long register " +
  "restrict return short signed sizeof static struct switch typedef union unsigned void volatile while bool true false " +
  "class namespace template typename public private protected virtual override final new delete this nullptr using " +
  "try catch throw operator friend constexpr noexcept static_cast dynamic_cast reinterpret_cast const_cast include define";
const JS_KEYWORDS =
  "async await break case catch class const continue debugger default delete do else enum export extends false finally " +
  "for from function get if implements import in instanceof interface let new null of package private protected public " +
  "readonly return set static super switch this throw true try type typeof undefined var void while with yield as " +
  "declare keyof namespace abstract satisfies infer is never unknown any string number boolean symbol bigint object";

const dq = (multi = false): Str => ({ open: '"', close: '"', esc: true, multi });
const sq = (multi = false): Str => ({ open: "'", close: "'", esc: true, multi });
const bq: Str = { open: "`", close: "`", esc: true, multi: true };

function lang(name: string, l: Partial<Lang>): Lang {
  return { name, line: [], block: [], strings: [], keywords: new Set(), ...l };
}

const SLASH = { line: ["//"], block: [["/*", "*/"]] as [string, string][] };

const LANGS: Record<string, Lang> = {
  rust: lang("Rust", {
    ...SLASH,
    strings: [
      { open: 'r#"', close: '"#', esc: false, multi: true },
      { open: 'b"', close: '"', esc: true, multi: true },
      dq(true),
      sq(),
    ],
    charQuote: true,
    keywords: words(
      "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut " +
        "pub ref return self Self static struct super trait true type unsafe use where while macro_rules union " +
        "Some None Ok Err Box Vec String Option Result",
    ),
  }),
  ts: lang("TypeScript", { ...SLASH, strings: [dq(), sq(), bq], keywords: words(JS_KEYWORDS) }),
  js: lang("JavaScript", { ...SLASH, strings: [dq(), sq(), bq], keywords: words(JS_KEYWORDS) }),
  python: lang("Python", {
    line: ["#"],
    strings: [
      { open: '"""', close: '"""', esc: true, multi: true },
      { open: "'''", close: "'''", esc: true, multi: true },
      dq(),
      sq(),
    ],
    keywords: words(
      "False None True and as assert async await break class continue def del elif else except finally for from global if " +
        "import in is lambda nonlocal not or pass raise return try while with yield match case self cls print",
    ),
  }),
  go: lang("Go", {
    ...SLASH,
    strings: [dq(), { open: "`", close: "`", esc: false, multi: true }, sq()],
    keywords: words(
      "break case chan const continue default defer else fallthrough for func go goto if import interface map package " +
        "range return select struct switch type var true false nil iota error string int int64 uint byte rune bool float64",
    ),
  }),
  c: lang("C/C++", { ...SLASH, line: ["//", "#"], strings: [dq(), sq()], keywords: words(C_KEYWORDS) }),
  java: lang("Java", {
    ...SLASH,
    strings: [{ open: '"""', close: '"""', esc: true, multi: true }, dq(), sq()],
    keywords: words(
      "abstract assert boolean break byte case catch char class const continue default do double else enum extends final " +
        "finally float for if implements import instanceof int interface long native new package private protected public " +
        "return short static super switch synchronized this throw throws transient try void volatile while true false null " +
        "var record val fun when object data sealed override open internal suspend let lateinit companion is in out " +
        "func struct protocol extension guard self Self nil import async await using namespace readonly get set",
    ),
  }),
  json: lang("JSON", { strings: [dq()], keywords: words("true false null"), jsonKeys: true }),
  jsonc: lang("JSON", { ...SLASH, strings: [dq()], keywords: words("true false null"), jsonKeys: true }),
  toml: lang("TOML", {
    line: ["#"],
    strings: [
      { open: '"""', close: '"""', esc: true, multi: true },
      { open: "'''", close: "'''", esc: false, multi: true },
      dq(),
      { open: "'", close: "'", esc: false, multi: false },
    ],
    keywords: words("true false"),
    keyBefore: /^(\s*)([A-Za-z0-9_.\-"']+)(?=\s*=)/,
    section: true,
  }),
  ini: lang("INI", {
    line: ["#", ";"],
    strings: [dq()],
    keywords: words("true false yes no on off"),
    keyBefore: /^(\s*)([^=\s;#[][^=]*?)(?=\s*=)/,
    section: true,
  }),
  yaml: lang("YAML", {
    line: ["#"],
    strings: [dq(), { open: "'", close: "'", esc: false, multi: false }],
    keywords: words("true false null yes no on off ~"),
    keyBefore: /^(\s*-?\s*)([^\s#:"'][^#:]*?)(?=:(\s|$))/,
  }),
  css: lang("CSS", {
    block: [["/*", "*/"]],
    line: [],
    strings: [dq(), sq()],
    keywords: words("important inherit initial unset none auto"),
    at: true,
  }),
  scss: lang("SCSS", {
    ...SLASH,
    strings: [dq(), sq()],
    keywords: words("important inherit initial unset none auto"),
    at: true,
  }),
  html: lang("HTML", { block: [["<!--", "-->"]], strings: [dq(), sq()], tags: true }),
  shell: lang("Shell", {
    line: ["#"],
    strings: [
      { open: '"', close: '"', esc: true, multi: true },
      { open: "'", close: "'", esc: false, multi: true },
    ],
    keywords: words(
      "if then else elif fi for while until do done case esac in function return local export readonly set unset shift " +
        "exit echo source alias cd test true false",
    ),
    vars: true,
  }),
  sql: lang("SQL", {
    line: ["--"],
    block: [["/*", "*/"]],
    strings: [{ open: "'", close: "'", esc: false, multi: true }, dq()],
    keywords: words(
      "select from where and or not insert into values update set delete create table index view drop alter add column " +
        "primary key foreign references join left right inner outer on group by order having limit offset as distinct " +
        "union all null is in like between case when then else end exists default unique check returning with " +
        "SELECT FROM WHERE AND OR NOT INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE INDEX VIEW DROP ALTER ADD COLUMN " +
        "PRIMARY KEY FOREIGN REFERENCES JOIN LEFT RIGHT INNER OUTER ON GROUP BY ORDER HAVING LIMIT OFFSET AS DISTINCT " +
        "UNION ALL NULL IS IN LIKE BETWEEN CASE WHEN THEN ELSE END EXISTS DEFAULT UNIQUE CHECK RETURNING WITH",
    ),
  }),
  lua: lang("Lua", {
    line: ["--"],
    block: [["--[[", "]]"]],
    strings: [{ open: "[[", close: "]]", esc: false, multi: true }, dq(), sq()],
    keywords: words(
      "and break do else elseif end false for function goto if in local nil not or repeat return then true until while",
    ),
  }),
  ruby: lang("Ruby", {
    line: ["#"],
    strings: [dq(true), sq(true)],
    keywords: words(
      "alias and begin break case class def defined? do else elsif end ensure false for if in module next nil not or redo " +
        "rescue retry return self super then true undef unless until when while yield require attr_accessor puts",
    ),
  }),
  markdown: lang("Markdown", { markdown: true }),
  make: lang("Makefile", {
    line: ["#"],
    strings: [dq(), sq()],
    keywords: words("ifeq ifneq ifdef ifndef else endif include define endef export"),
    vars: true,
  }),
  text: lang("Text", {}),
};

const EXT: Record<string, string> = {
  rs: "rust",
  ts: "ts",
  tsx: "ts",
  mts: "ts",
  cts: "ts",
  js: "js",
  jsx: "js",
  mjs: "js",
  cjs: "js",
  py: "python",
  pyi: "python",
  go: "go",
  c: "c",
  h: "c",
  cc: "c",
  cpp: "c",
  cxx: "c",
  hpp: "c",
  hh: "c",
  m: "c",
  mm: "c",
  zig: "c",
  glsl: "c",
  wgsl: "c",
  proto: "c",
  java: "java",
  kt: "java",
  kts: "java",
  swift: "java",
  cs: "java",
  scala: "java",
  dart: "java",
  groovy: "java",
  gradle: "java",
  json: "json",
  jsonl: "json",
  geojson: "json",
  lock: "json",
  jsonc: "jsonc",
  json5: "jsonc",
  toml: "toml",
  ini: "ini",
  cfg: "ini",
  conf: "ini",
  properties: "ini",
  editorconfig: "ini",
  yaml: "yaml",
  yml: "yaml",
  css: "css",
  scss: "scss",
  less: "scss",
  sass: "scss",
  html: "html",
  htm: "html",
  xml: "html",
  svg: "html",
  vue: "html",
  svelte: "html",
  plist: "html",
  sh: "shell",
  bash: "shell",
  zsh: "shell",
  fish: "shell",
  ksh: "shell",
  env: "shell",
  ps1: "shell",
  sql: "sql",
  lua: "lua",
  rb: "ruby",
  rake: "ruby",
  gemspec: "ruby",
  md: "markdown",
  markdown: "markdown",
  mdx: "markdown",
  mk: "make",
};

const NAMES: Record<string, string> = {
  makefile: "make",
  gnumakefile: "make",
  dockerfile: "shell",
  containerfile: "shell",
  ".bashrc": "shell",
  ".zshrc": "shell",
  ".profile": "shell",
  ".gitignore": "shell",
  ".dockerignore": "shell",
  ".env": "shell",
  "cargo.lock": "toml",
  "package-lock.json": "json",
  gemfile: "ruby",
  rakefile: "ruby",
};

// The language for a file, by its name.
export function languageOf(path: string): Lang {
  const name = (path.split("/").pop() || "").toLowerCase();
  if (NAMES[name]) return LANGS[NAMES[name]];
  if (name.startsWith(".env")) return LANGS.shell;
  if (name.startsWith("dockerfile")) return LANGS.shell;
  const ext = name.includes(".") ? name.split(".").pop()! : "";
  if (ext === "lock" && name !== "package-lock.json") return name === "cargo.lock" ? LANGS.toml : LANGS.text;
  return LANGS[EXT[ext] || "text"];
}

const IDENT = /[A-Za-z_$][\w$?]*/y;
const NUMBER =
  /(?:0[xX][0-9a-fA-F_]+|0[bB][01_]+|0[oO][0-7_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d+)?)(?:[a-zA-Z%]+\d*)?/y;
const CHAR_LIT = /'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^'\\])'/y;
const FENCE = /^(\s*)(`{3,}|~{3,})/;

function at(re: RegExp, s: string, i: number): string | null {
  re.lastIndex = i;
  const m = re.exec(s);
  return m ? m[0] : null;
}

// Where a string that started before `from` ends on this line: the index just past its close, or -1.
function closeOf(line: string, from: number, close: string, esc: boolean): number {
  for (let i = from; i < line.length; i++) {
    if (esc && line[i] === "\\") {
      i++;
      continue;
    }
    if (line.startsWith(close, i)) return i + close.length;
  }
  return -1;
}

function markdownLine(line: string, state: State): { toks: Tok[]; state: State } {
  if (state && state.in === "fence") {
    const m = FENCE.exec(line);
    if (m && m[2][0] === state.close[0] && m[2].length >= state.close.length && !line.slice(m[0].length).trim())
      return { toks: [[line, "tok-c"]], state: null };
    return { toks: [[line, "tok-s"]], state };
  }
  const f = FENCE.exec(line);
  if (f) return { toks: [[line, "tok-c"]], state: { in: "fence", close: f[2] } };
  if (/^\s{0,3}#{1,6}(\s|$)/.test(line)) return { toks: [[line, "tok-k"]], state: null };
  if (/^\s{0,3}>/.test(line)) return { toks: [[line, "tok-c"]], state: null };
  const toks: Tok[] = [];
  const list = /^(\s*)([-*+]|\d+[.)])(\s+)/.exec(line);
  let i = 0;
  if (list) {
    toks.push([list[1], null], [list[2], "tok-n"], [list[3], null]);
    i = list[0].length;
  }
  let plain = "";
  const flush = () => {
    if (plain) toks.push([plain, null]);
    plain = "";
  };
  while (i < line.length) {
    if (line[i] === "`") {
      const end = line.indexOf("`", i + 1);
      if (end > i) {
        flush();
        toks.push([line.slice(i, end + 1), "tok-s"]);
        i = end + 1;
        continue;
      }
    }
    if ((line.startsWith("**", i) || line.startsWith("__", i)) && i + 2 < line.length) {
      const mark = line.slice(i, i + 2);
      const end = line.indexOf(mark, i + 2);
      if (end > i + 2) {
        flush();
        toks.push([line.slice(i, end + 2), "tok-k"]);
        i = end + 2;
        continue;
      }
    }
    plain += line[i++];
  }
  flush();
  return { toks, state: null };
}

// One line, starting in `state`: its tokens and the state the next line starts in.
export function tokenizeLine(line: string, lang: Lang, state: State): { toks: Tok[]; state: State } {
  if (lang.markdown) return markdownLine(line, state);
  const toks: Tok[] = [];
  let plain = "";
  const flush = () => {
    if (plain) toks.push([plain, null]);
    plain = "";
  };
  const push = (text: string, cls: Cls) => {
    if (!text) return;
    flush();
    toks.push([text, cls]);
  };
  let i = 0;
  // Carry on with a comment or a string from the line before.
  if (state && state.in === "c") {
    const end = line.indexOf(state.close);
    if (end < 0) return { toks: line ? [[line, "tok-c"]] : [], state };
    push(line.slice(0, end + state.close.length), "tok-c");
    i = end + state.close.length;
  } else if (state && state.in === "s") {
    const end = closeOf(line, 0, state.close, state.esc);
    if (end < 0) return { toks: line ? [[line, "tok-s"]] : [], state };
    push(line.slice(0, end), "tok-s");
    i = end;
  }
  if (i === 0) {
    if (lang.section && /^\s*\[[^\]]*\]\s*(#.*)?$/.test(line)) {
      const m = /^(\s*\[[^\]]*\])(.*)$/.exec(line)!;
      push(m[1], "tok-k");
      if (m[2]) push(m[2], m[2].trim().startsWith("#") ? "tok-c" : null);
      return { toks, state: null };
    }
    if (lang.keyBefore) {
      const m = lang.keyBefore.exec(line);
      if (m?.[2] && !lang.line.some((c) => m[2].trimStart().startsWith(c))) {
        if (m[1]) plain += m[1];
        push(m[2], "tok-k");
        i = m[0].length;
      }
    }
  }
  let inTag = false;
  while (i < line.length) {
    const ch = line[i];
    if (
      lang.line.some((c) => line.startsWith(c, i)) &&
      !(lang.vars && ch === "#" && i > 0 && /[\w$]/.test(line[i - 1]))
    ) {
      push(line.slice(i), "tok-c");
      return { toks, state: null };
    }
    const block = lang.block.find(([o]) => line.startsWith(o, i));
    if (block) {
      const end = line.indexOf(block[1], i + block[0].length);
      if (end < 0) {
        push(line.slice(i), "tok-c");
        return { toks, state: { in: "c", close: block[1] } };
      }
      push(line.slice(i, end + block[1].length), "tok-c");
      i = end + block[1].length;
      continue;
    }
    if (lang.charQuote && ch === "'") {
      const lit = at(CHAR_LIT, line, i);
      if (lit) {
        push(lit, "tok-s");
        i += lit.length;
      } else plain += line[i++];
      continue;
    }
    if (!lang.tags || inTag) {
      const s = lang.strings.find(
        (x) => line.startsWith(x.open, i) && !(x.open.length > 1 && /\w/.test(line[i - 1] || "")),
      );
      if (s) {
        const end = closeOf(line, i + s.open.length, s.close, s.esc);
        if (end < 0) {
          push(line.slice(i), "tok-s");
          return { toks, state: s.multi ? { in: "s", close: s.close, esc: s.esc } : null };
        }
        const text = line.slice(i, end);
        const key = lang.jsonKeys && /^\s*:/.test(line.slice(end));
        push(text, key ? "tok-k" : "tok-s");
        i = end;
        continue;
      }
    }
    if (lang.tags) {
      const tag = /<\/?[A-Za-z][\w:.-]*/y;
      tag.lastIndex = i;
      const m = tag.exec(line);
      if (m) {
        push(m[0], "tok-k");
        i += m[0].length;
        inTag = true;
        continue;
      }
      if (ch === ">" || line.startsWith("/>", i)) inTag = false;
      plain += line[i++];
      continue;
    }
    if (lang.vars && ch === "$") {
      const v = /\$(?:\{[^}]*\}|\(\(?[^)]*\)?\)|[A-Za-z_]\w*|[0-9@#?*!$-])/y;
      v.lastIndex = i;
      const m = v.exec(line);
      if (m) {
        push(m[0], "tok-n");
        i += m[0].length;
        continue;
      }
    }
    if (lang.at && ch === "@") {
      const m = at(/@[\w-]+/y, line, i);
      if (m) {
        push(m, "tok-k");
        i += m.length;
        continue;
      }
    }
    if (/[0-9]/.test(ch) && !/[\w$]/.test(line[i - 1] || "")) {
      const n = at(NUMBER, line, i);
      if (n) {
        push(n, "tok-n");
        i += n.length;
        continue;
      }
    }
    if (/[A-Za-z_$]/.test(ch) && !/[\w$]/.test(line[i - 1] || "")) {
      const w = at(IDENT, line, i)!;
      if (lang.keywords.has(w)) push(w, "tok-k");
      else plain += w;
      i += w.length;
      continue;
    }
    plain += line[i++];
  }
  flush();
  return { toks, state: null };
}

const stateKey = (s: State) => (s ? `${s.in}:${s.close}` : "");

// Highlights a document's lines on demand: the state at the start of each line is worked out once and kept until a
// line above it changes, so typing redoes only the lines from the edit down to where the state settles again.
export class Highlighter {
  private lang: Lang;
  private lines: string[] = [];
  private starts: State[] = [null]; // the state each line starts in, worked out up to starts.length - 1
  private cache = new Map<string, Tok[]>();

  constructor(lang: Lang) {
    this.lang = lang;
  }

  setLines(lines: string[]) {
    // Keep the start states up to the first line that changed.
    let same = 0;
    const n = Math.min(lines.length, this.lines.length);
    while (same < n && lines[same] === this.lines[same]) same++;
    this.lines = lines;
    this.starts.length = Math.min(this.starts.length, same + 1);
    if (this.cache.size > 20000) this.cache.clear();
  }

  private stateAt(i: number): State {
    while (this.starts.length <= i) {
      const k = this.starts.length - 1;
      this.starts.push(tokenizeLine(this.lines[k] ?? "", this.lang, this.starts[k]).state);
    }
    return this.starts[i];
  }

  // The tokens of line `i`.
  line(i: number): Tok[] {
    const text = this.lines[i] ?? "";
    const st = this.stateAt(i);
    const key = `${stateKey(st)}\u0000${text}`;
    let toks = this.cache.get(key);
    if (!toks) {
      toks = tokenizeLine(text, this.lang, st).toks;
      this.cache.set(key, toks);
    }
    return toks;
  }
}
