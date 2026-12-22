// What the `browser` command runs in a page. Each call evaluates `(LIB)().NAME(...ARGS)`: the outline hands out refs
// (e1, e2…) and keeps their elements on the page, so the next call, in another run of the command, can act on them.
(function () {
  const KEY = Symbol.for('leeway.browser');
  const store = window[KEY] || (window[KEY] = { refs: new Map() });
  const MAX_CHARS = 40000;
  const SKIP = new Set(['script', 'style', 'noscript', 'template', 'head', 'meta', 'link', 'title', 'svg']);
  const INPUT = { button: 'button', submit: 'button', reset: 'button', image: 'button', checkbox: 'checkbox', radio: 'radio',
    range: 'slider', number: 'spinbutton', search: 'searchbox', file: 'button', color: 'button' };
  const TAGS = { a: (e) => (e.hasAttribute('href') ? 'link' : ''), button: () => 'button', select: (e) => (e.multiple || e.size > 1 ? 'listbox' : 'combobox'),
    option: () => 'option', textarea: () => 'textbox', img: (e) => (e.getAttribute('alt') === '' ? '' : 'img'),
    h1: () => 'heading', h2: () => 'heading', h3: () => 'heading', h4: () => 'heading', h5: () => 'heading', h6: () => 'heading',
    nav: () => 'navigation', main: () => 'main', form: () => 'form', ul: () => 'list', ol: () => 'list', li: () => 'listitem',
    table: () => 'table', tr: () => 'row', td: () => 'cell', th: () => 'columnheader', dialog: () => 'dialog', summary: () => 'button',
    details: () => 'group' };
  const ACT = new Set(['button', 'link', 'textbox', 'searchbox', 'checkbox', 'radio', 'combobox', 'listbox', 'option', 'menuitem',
    'menuitemcheckbox', 'menuitemradio', 'tab', 'switch', 'slider', 'spinbutton', 'treeitem']);
  const FROM_CONTENT = new Set(['button', 'link', 'heading', 'option', 'tab', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'treeitem',
    'cell', 'columnheader', 'switch', 'checkbox', 'radio']);
  const text = (s) => (s || '').replace(/\s+/g, ' ').trim();
  const clip = (s, n) => (s.length > n ? s.slice(0, n) + '…' : s);
  const role = (e) => {
    const r = (e.getAttribute('role') || '').trim().split(/\s+/)[0];
    if (r) return r === 'none' || r === 'presentation' ? '' : r;
    const t = e.localName;
    if (t === 'input') return e.type === 'hidden' ? null : INPUT[e.type] || 'textbox';
    if (e.isContentEditable && !(e.parentElement && e.parentElement.isContentEditable)) return 'textbox';
    return TAGS[t] ? TAGS[t](e) : '';
  };
  const hidden = (e) => {
    if (e.hidden || e.getAttribute('aria-hidden') === 'true') return true;
    const s = getComputedStyle(e);
    return s.display === 'none' || s.visibility === 'hidden' || s.visibility === 'collapse';
  };
  const name = (e, r) => {
    const by = e.getAttribute('aria-labelledby');
    if (by) {
      const t = text(by.split(/\s+/).map((id) => { const l = document.getElementById(id); return l ? l.textContent : ''; }).join(' '));
      if (t) return t;
    }
    const aria = text(e.getAttribute('aria-label'));
    if (aria) return aria;
    const t = e.localName;
    if (t === 'input' || t === 'textarea' || t === 'select') {
      if (t === 'input' && ['button', 'submit', 'reset'].includes(e.type)) return text(e.value) || (e.type === 'submit' ? 'Submit' : '');
      if (t === 'input' && e.type === 'image') return text(e.alt);
      const l = e.labels && e.labels[0];
      if (l) return text(l.textContent);
      return text(e.getAttribute('placeholder')) || text(e.title);
    }
    if (t === 'img') return text(e.alt) || text(e.title);
    if (FROM_CONTENT.has(r)) return text(e.innerText || e.textContent) || text(e.title);
    return text(e.title);
  };
  const states = (e, r) => {
    const s = [];
    const lvl = /^h([1-6])$/.exec(e.localName);
    if (r === 'heading') s.push('level=' + (Number(e.getAttribute('aria-level')) || (lvl ? Number(lvl[1]) : 2)));
    if ('checked' in e && (e.type === 'checkbox' || e.type === 'radio')) { if (e.checked) s.push('checked'); }
    else if (e.getAttribute('aria-checked') === 'true') s.push('checked');
    if (e.getAttribute('aria-pressed') === 'true') s.push('pressed');
    if (e.hasAttribute('aria-expanded')) s.push(e.getAttribute('aria-expanded') === 'true' ? 'expanded' : 'collapsed');
    if (e.localName === 'option' ? e.selected : e.getAttribute('aria-selected') === 'true') s.push('selected');
    if (e.disabled || e.getAttribute('aria-disabled') === 'true') s.push('disabled');
    if (e.required) s.push('required');
    if (e === document.activeElement) s.push('focused');
    return s;
  };
  const value = (e, r) => {
    if (!['textbox', 'searchbox', 'spinbutton', 'combobox', 'slider'].includes(r)) return '';
    if (e.localName === 'select') return text(e.selectedOptions[0] ? e.selectedOptions[0].label : '');
    if (e.type === 'password') return e.value ? '••••' : '';
    if ('value' in e) return String(e.value);
    if (e.isContentEditable) return text(e.innerText);
    return '';
  };
  const find = (ref) => {
    const e = store.refs.get(String(ref).replace(/^ref=/, ''));
    if (!e || !e.isConnected) throw new Error('The page has no ' + ref + ' now. Run `browser snapshot` again and use the refs it gives.');
    return e;
  };
  const inView = (e) => {
    const r = e.getBoundingClientRect();
    if (r.top < 0 || r.left < 0 || r.bottom > innerHeight || r.right > innerWidth) e.scrollIntoView({ block: 'center', inline: 'center' });
  };
  return {
    outline() {
      store.refs = new Map();
      let out = '', cut = false;
      const line = (depth, s) => {
        if (out.length > MAX_CHARS) { cut = true; return; }
        out += '  '.repeat(depth) + '- ' + s + '\n';
      };
      const walk = (node, depth, parentName) => {
        for (const c of node.childNodes) {
          if (cut) return;
          if (c.nodeType === 3) {
            const t = text(c.data);
            if (t && t !== parentName) line(depth, 'text: ' + clip(t, 400));
            continue;
          }
          if (c.nodeType !== 1 || SKIP.has(c.localName) || hidden(c)) continue;
          const r = role(c);
          if (r === null) continue;
          if (r === 'iframe' || c.localName === 'iframe') { line(depth, 'iframe (not read)'); continue; }
          const n = r ? clip(name(c, r), 200) : '';
          if (!r) { walk(c.shadowRoot || c, depth, parentName); continue; }
          let s = r + (n ? ' "' + n.replace(/"/g, "'") + '"' : '');
          const extra = states(c, r);
          if (ACT.has(r)) {
            const id = 'e' + (store.refs.size + 1);
            store.refs.set(id, c);
            extra.unshift('ref=' + id);
          }
          if (extra.length) s += ' [' + extra.join(', ') + ']';
          const v = clip(value(c, r), 200);
          if (v && v !== n) s += ': ' + v;
          if (r === 'link' && c.href) s += ' -> ' + clip(c.href, 160);
          line(depth, s);
          if (!['textbox', 'searchbox', 'combobox', 'listbox'].includes(r) || c.localName === 'select') walk(c.shadowRoot || c, depth + 1, n);
        }
      };
      if (document.body) walk(document.body, 0, '');
      if (cut) out += '… (the page goes on; `browser text` gives all its text)\n';
      return out;
    },
    text() {
      const t = document.body ? document.body.innerText : '';
      return t.length > 100000 ? t.slice(0, 100000) + '\n… (cut)' : t;
    },
    state() {
      return { url: location.href, title: document.title, ready: document.readyState };
    },
    point(ref) {
      const e = find(ref);
      inView(e);
      const r = [...e.getClientRects()].find((r) => r.width > 0 && r.height > 0);
      if (!r) throw new Error(ref + ' has no place on the page to press (it may be hidden).');
      return [r.x + r.width / 2, r.y + r.height / 2];
    },
    focus(ref, clear) {
      const e = find(ref);
      inView(e);
      e.focus();
      if (clear) {
        if (typeof e.select === 'function') e.select();
        else if (e.isContentEditable) { const s = getSelection(); s.removeAllRanges(); const g = document.createRange(); g.selectNodeContents(e); s.addRange(g); }
      }
      const a = document.activeElement;
      if (a !== e && !(a && e.contains(a))) throw new Error(ref + " can't take typing (it isn't a field).");
      return true;
    },
    pick(ref, wanted) {
      const e = find(ref);
      if (e.localName !== 'select') throw new Error(ref + ' is not a list to pick from; press it with `browser click` instead.');
      const got = [];
      for (const o of e.options) {
        const on = wanted.some((w) => w === o.value || w === text(o.label) || w === text(o.textContent));
        if (on && (e.multiple || !got.length)) { o.selected = true; got.push(text(o.label)); } else if (e.multiple) o.selected = false;
      }
      if (!got.length) throw new Error('No option of ' + ref + ' matches ' + JSON.stringify(wanted) + '.');
      e.dispatchEvent(new Event('input', { bubbles: true }));
      e.dispatchEvent(new Event('change', { bubbles: true }));
      return got;
    },
    scroll(where) {
      if (/^e\d+$/.test(where)) find(where).scrollIntoView({ block: 'center' });
      else window.scrollBy(0, (where === 'up' ? -0.8 : 0.8) * innerHeight);
      const max = Math.max(1, document.documentElement.scrollHeight - innerHeight);
      return Math.round((100 * scrollY) / max);
    },
    has(t) {
      return (document.body ? document.body.innerText : '').includes(t);
    },
    size() {
      const d = document.documentElement;
      return [Math.max(d.scrollWidth, innerWidth), Math.max(d.scrollHeight, innerHeight)];
    },
  };
})
