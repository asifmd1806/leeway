// Inline mention authorization only comes from an explicit autocomplete selection. Raw text,
// pasted @names, or unresolved/edited tokens are discussion text and cannot start a bot.
export interface MentionToken {
  start: number;
  end: number;
  text: string;
  targets: string[];
  channel: boolean;
}

export interface MentionDraft {
  text: string;
  tokens: MentionToken[];
  required: boolean;
}

export const emptyMentionDraft: MentionDraft = { text: "", tokens: [], required: false };

function intact(text: string, token: MentionToken) {
  return (
    text.slice(token.start, token.end) === token.text &&
    (token.start === 0 || /\s/.test(text[token.start - 1])) &&
    (token.end === text.length || /[\s,.;:!?)]/.test(text[token.end]))
  );
}

// Identify the changed range from the textarea's old selection and new caret. When the edit
// cannot be reconstructed unambiguously (IME, undo, unusual paste), invalidate all authorizations.
export function editMentions(
  draft: MentionDraft,
  text: string,
  before: { start: number; end: number },
  caret: number,
): MentionDraft {
  const old = draft.text;
  let { start, end } = before;
  if (start === end && text.length < old.length) {
    const removed = old.length - text.length;
    if (caret < start) start = caret;
    else end += removed;
  }
  const inserted = text.length - old.length + end - start;
  if (
    start < 0 ||
    end > old.length ||
    inserted < 0 ||
    caret !== start + inserted ||
    old.slice(0, start) !== text.slice(0, start) ||
    old.slice(end) !== text.slice(start + inserted)
  ) {
    return { text, tokens: [], required: false };
  }
  const shift = inserted - (end - start);
  const tokens = draft.tokens
    .flatMap((token) => {
      // Even a same-length replacement inside a selected token removes its authority.
      if (token.end <= start) return [token];
      if (token.start >= end) return [{ ...token, start: token.start + shift, end: token.end + shift }];
      return [];
    })
    .filter((token) => intact(text, token));
  return { text, tokens, required: tokens.length > 0 && draft.required };
}

export function selectMention(
  draft: MentionDraft,
  start: number,
  end: number,
  name: string,
  targets: string[],
  channel: boolean,
): MentionDraft {
  const text = "@" + name;
  const next = draft.text.slice(0, start) + text + " " + draft.text.slice(end);
  const edited = editMentions(draft, next, { start, end }, start + text.length + 1);
  return {
    ...edited,
    required: draft.required,
    tokens: [...edited.tokens, { start, end: start + text.length, text, targets: [...new Set(targets)], channel }],
  };
}

export function mentionRecipients(draft: MentionDraft) {
  const tokens = draft.tokens.filter((t) => intact(draft.text, t));
  return {
    targets: [...new Set(tokens.flatMap((t) => t.targets))].sort(),
    channel: tokens.some((t) => t.channel),
    required: tokens.length > 0 && draft.required,
  };
}

export function mentionQuery(draft: MentionDraft, caret: number): { start: number; query: string } | null {
  if (draft.tokens.some((t) => t.start <= caret && caret <= t.end)) return null;
  const match = /(?:^|\s)@([^\s@]*)$/.exec(draft.text.slice(0, caret));
  return match ? { start: caret - match[1].length - 1, query: match[1].toLowerCase() } : null;
}
