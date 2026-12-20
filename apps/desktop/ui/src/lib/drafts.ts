// What the person has typed in a chat's message box and not sent, kept per chat in this window's IndexedDB, so it is
// there again after switching chats or reopening the app. Typing is written once it rests for a second, and at once
// when the window loses focus, is hidden or closes. Sending clears it, and so does deleting the chat. When the chat
// list loads, a draft whose chat isn't in it is dropped once it is a month old: threads and chats on a computer
// that is offline aren't listed, and their drafts stay until then. Nothing secret goes here: it is only what was typed.

const DB = "leeway";
const STORE = "drafts";
const REST_MS = 1000;
const UNLISTED_KEEP_MS = 30 * 24 * 3600 * 1000;

interface Draft {
  id: string;
  text: string;
  at: number;
}

let opening: Promise<IDBDatabase | null> | null = null;

function db(): Promise<IDBDatabase | null> {
  if (!opening) {
    opening = new Promise((resolve) => {
      try {
        const req = indexedDB.open(DB, 1);
        req.onupgradeneeded = () => {
          if (!req.result.objectStoreNames.contains(STORE)) req.result.createObjectStore(STORE, { keyPath: "id" });
        };
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => resolve(null);
        req.onblocked = () => resolve(null);
      } catch {
        resolve(null); // storage can be off
      }
    });
  }
  return opening;
}

function run<T>(
  mode: IDBTransactionMode,
  fn: (s: IDBObjectStore) => { result: unknown } | undefined,
): Promise<T | undefined> {
  return db().then(
    (d) =>
      new Promise((resolve) => {
        if (!d) return resolve(undefined);
        try {
          const tx = d.transaction(STORE, mode);
          const req = fn(tx.objectStore(STORE));
          tx.oncomplete = () => resolve(req ? (req.result as T) : undefined);
          tx.onerror = () => resolve(undefined);
          tx.onabort = () => resolve(undefined);
        } catch {
          resolve(undefined);
        }
      }),
  );
}

// Writes waiting for the typing to rest, by chat.
const waiting = new Map<string, { timer: ReturnType<typeof setTimeout>; text: string }>();

function write(id: string, text: string) {
  waiting.delete(id);
  const body = text.trim() ? text : "";
  void run("readwrite", (s) => (body ? s.put({ id, text: body, at: Date.now() } satisfies Draft) : s.delete(id)));
}

/** The draft kept for chat `id`, or "" when there is none. A write still waiting counts. */
export async function draftOf(id: string): Promise<string> {
  const w = waiting.get(id);
  if (w) return w.text;
  const d = await run<Draft>("readonly", (s) => s.get(id));
  return d && typeof d.text === "string" ? d.text : "";
}

/** Keep `text` as chat `id`'s draft once typing rests; an empty text drops it. */
export function keepDraft(id: string, text: string) {
  const before = waiting.get(id);
  if (before) clearTimeout(before.timer);
  waiting.set(id, { timer: setTimeout(() => write(id, text), REST_MS), text });
}

/** Write chat `id`'s waiting draft now (switching away from it). */
export function flushDraft(id: string) {
  const w = waiting.get(id);
  if (!w) return;
  clearTimeout(w.timer);
  write(id, w.text);
}

/** Drop chat `id`'s draft at once: it was sent, or the chat was deleted. */
export function dropDraft(id: string) {
  const w = waiting.get(id);
  if (w) clearTimeout(w.timer);
  waiting.delete(id);
  void run("readwrite", (s) => s.delete(id));
}

/** With the full list of chats: drop the drafts of chats that are gone. */
export async function keepDraftsOf(listed: Iterable<string>) {
  const ids = new Set(listed);
  const all = (await run<Draft[]>("readonly", (s) => s.getAll())) || [];
  const now = Date.now();
  const gone = all
    .filter((d) => !ids.has(d.id) && !waiting.has(d.id) && now - (d.at || 0) > UNLISTED_KEEP_MS)
    .map((d) => d.id);
  if (gone.length)
    await run("readwrite", (s) => {
      for (const id of gone) s.delete(id);
    });
}

function flushAll() {
  for (const id of [...waiting.keys()]) flushDraft(id);
}

if (typeof window !== "undefined") {
  window.addEventListener("blur", flushAll);
  window.addEventListener("pagehide", flushAll);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") flushAll();
  });
}
