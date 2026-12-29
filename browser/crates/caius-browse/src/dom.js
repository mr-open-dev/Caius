// The browser side that scripts of a page see. N holds the native functions; pages never get it.
(function (N) {
'use strict';
const G = globalThis, nodes = new Map(), heard = new Set(), LS = Symbol('listeners');
const hide = (o, k, v) => Object.defineProperty(o, k, { value: v, writable: true, configurable: true, enumerable: false });
const now = () => N.now();
const log = (level, args) => N.log(level, args.map(show).join(' '));
function show(x) {
  if (typeof x === 'string') return x;
  if (x instanceof Error) return x.stack || `${x.name}: ${x.message}`;
  if (x instanceof Node) return `<${(x.localName || x.nodeName)}>`;
  if (x && typeof x === 'object') { try { return JSON.stringify(x); } catch { return Object.prototype.toString.call(x); } }
  return String(x);
}
function report(e) {
  N.log('error', show(e));
  try { fire(G, new ErrorEvent('error', { message: String(e && e.message || e), error: e })); } catch {}
}

// ---- events ----
class Event {
  constructor(type, init) {
    init = init || {};
    hide(this, '_s', { target: null, current: null, phase: 0, stop: false, now: false, no: false, path: [] });
    this.type = String(type); this.bubbles = !!init.bubbles; this.cancelable = !!init.cancelable; this.composed = !!init.composed;
    this.timeStamp = now(); this.isTrusted = !!init.isTrusted;
    for (const k in init) if (!(k in this)) this[k] = init[k];
  }
  get target() { return this._s.target; } get srcElement() { return this._s.target; } get currentTarget() { return this._s.current; }
  get eventPhase() { return this._s.phase; } get defaultPrevented() { return this._s.no; } get returnValue() { return !this._s.no; }
  set returnValue(v) { if (!v) this.preventDefault(); }
  get cancelBubble() { return this._s.stop; } set cancelBubble(v) { if (v) this._s.stop = true; }
  preventDefault() { if (this.cancelable) this._s.no = true; }
  stopPropagation() { this._s.stop = true; }
  stopImmediatePropagation() { this._s.stop = this._s.now = true; }
  composedPath() { return this._s.path.slice(); }
  initEvent(t, b, c) { this.type = t; this.bubbles = !!b; this.cancelable = !!c; }
}
Object.assign(Event, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
const kinds = { Event };
const sub = (name, base, fields) => {
  const C = { [name]: class extends base { constructor(t, i) { super(t, i); for (const k in fields) if (!(k in this)) this[k] = fields[k]; } } }[name];
  return kinds[name] = C;
};
const mods = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, getModifierState() { return false; } };
const UIEvent = sub('UIEvent', Event, { detail: 0, view: G });
const MouseEvent = sub('MouseEvent', UIEvent, { clientX: 0, clientY: 0, pageX: 0, pageY: 0, screenX: 0, screenY: 0, offsetX: 0, offsetY: 0, x: 0, y: 0, movementX: 0, movementY: 0, button: 0, buttons: 0, relatedTarget: null, ...mods });
const PointerEvent = sub('PointerEvent', MouseEvent, { pointerId: 0, pointerType: 'mouse', isPrimary: true, width: 1, height: 1, pressure: 0 });
const KeyboardEvent = sub('KeyboardEvent', UIEvent, { key: '', code: '', keyCode: 0, which: 0, charCode: 0, repeat: false, isComposing: false, location: 0, ...mods });
const ErrorEvent = sub('ErrorEvent', Event, { message: '', error: null, filename: '', lineno: 0, colno: 0 });
sub('WheelEvent', MouseEvent, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 }); sub('InputEvent', UIEvent, { data: null, inputType: 'insertText', isComposing: false });
sub('FocusEvent', UIEvent, { relatedTarget: null }); sub('CustomEvent', Event, { detail: null }); sub('SubmitEvent', Event, { submitter: null }); sub('MessageEvent', Event, { data: null, origin: '' });
sub('PopStateEvent', Event, { state: null }); sub('HashChangeEvent', Event, {}); sub('ProgressEvent', Event, { loaded: 0, total: 0, lengthComputable: false }); sub('StorageEvent', Event, {});
sub('TouchEvent', UIEvent, { touches: [], changedTouches: [], targetTouches: [] }); sub('AnimationEvent', Event, {}); sub('TransitionEvent', Event, {}); sub('ClipboardEvent', Event, {}); sub('DragEvent', MouseEvent, {});
sub('CompositionEvent', UIEvent, { data: '' }); sub('PageTransitionEvent', Event, { persisted: false }); sub('CloseEvent', Event, {}); sub('PromiseRejectionEvent', Event, {}); sub('ToggleEvent', Event, {});

class EventTarget {
  addEventListener(type, fn, opt) {
    const me = this || G;
    if (!fn) return;
    if (!me[LS]) hide(me, LS, new Map());
    const capture = typeof opt === 'boolean' ? opt : !!(opt && opt.capture);
    let l = me[LS].get(type);
    if (!l) me[LS].set(type, l = []);
    if (l.some((x) => x.fn === fn && x.capture === capture)) return;
    l.push({ fn, capture, once: !!(opt && opt.once) });
    heard.add(type);
    if (opt && opt.signal) opt.signal.addEventListener('abort', () => me.removeEventListener(type, fn, opt));
  }
  removeEventListener(type, fn, opt) {
    const me = this || G, capture = typeof opt === 'boolean' ? opt : !!(opt && opt.capture), l = me[LS] && me[LS].get(type);
    if (!l) return;
    const i = l.findIndex((x) => x.fn === fn && x.capture === capture);
    if (i >= 0) l.splice(i, 1);
  }
  dispatchEvent(e) { return fire(this || G, e); }
}
function fire(target, ev) {
  const s = ev._s, path = [target];
  s.target = target; s.stop = s.now = false;
  if (target instanceof Node) {
    for (let p = target.parentNode; p; p = p.parentNode) path.push(p);
    if (path[path.length - 1] === document && ev.type !== 'load') path.push(G);
  }
  s.path = path;
  const run = (t, phase, capture) => {
    s.current = t; s.phase = phase;
    const l = t[LS] && t[LS].get(ev.type);
    if (l) for (const x of l.slice()) {
      if (x.capture !== capture || !l.includes(x)) continue;
      if (x.once) l.splice(l.indexOf(x), 1);
      try { typeof x.fn === 'function' ? x.fn.call(t, ev) : x.fn.handleEvent(ev); } catch (e) { report(e); }
      if (s.now) return;
    }
    if (!capture) {
      const h = handler(t, ev.type);
      if (h) { try { if (h.call(t, ev) === false) ev.preventDefault(); } catch (e) { report(e); } }
    }
  };
  for (let i = path.length - 1; i > 0 && !s.stop; i--) run(path[i], 1, true);
  if (!s.stop) run(target, 2, true);
  if (!s.stop) run(target, 2, false);
  if (ev.bubbles) for (let i = 1; i < path.length && !s.stop; i++) run(path[i], 3, false);
  s.current = null; s.phase = 0;
  return !s.no;
}
const ON = Symbol('on');
function handler(t, type) {
  const own = t[ON] && t[ON][type];
  if (own !== undefined) return typeof own === 'function' ? own : null;
  // Handlers written into the HTML, such as onclick="save()".
  if (t instanceof Element) {
    const code = t.getAttribute('on' + type);
    if (code) { let f = null; try { f = new Function('event', code); } catch (e) { report(e); } (t[ON] || hide(t, ON, {}) && t[ON])[type] = f; return f; }
  }
  return null;
}
const NAMES = 'click dblclick mousedown mouseup mousemove mouseover mouseout mouseenter mouseleave contextmenu pointerdown pointerup pointermove pointerover pointerout pointerenter pointerleave pointercancel keydown keyup keypress input change submit reset focus blur focusin focusout load error scroll wheel resize touchstart touchmove touchend touchcancel dragstart drag dragend dragenter dragover dragleave drop copy cut paste select toggle animationend transitionend beforeinput invalid abort message popstate hashchange unhandledrejection beforeunload DOMContentLoaded'.split(' ');
const withHandlers = (proto) => NAMES.forEach((n) => Object.defineProperty(proto, 'on' + n, {
  configurable: true,
  get() { return handler(this, n); },
  set(f) { if (!this[ON]) hide(this, ON, {}); this[ON][n] = f; heard.add(n); },
}));

// ---- nodes ----
class DOMException extends Error { constructor(m, n) { super(m); this.name = n || 'Error'; } }
const wrap = (id) => {
  if (id < 0) return null;
  let n = nodes.get(id);
  if (!n) { nodes.set(id, n = make(id)); }
  return n;
};
const list = (a) => { hide(a, 'item', (i) => a[i] || null); hide(a, 'namedItem', (k) => a.find((e) => e.id === k || e.name === k) || null); return a; };
const all = (ids) => list(ids.map(wrap));
const watchers = [];
function changed(type, target, added, removed, attributeName, oldValue) {
  for (const w of watchers) for (const t of w.on) {
    if (!t.opt[type] || !(t.node === target || t.opt.subtree && t.node.contains(target))) continue;
    if (type === 'attributes' && t.opt.attributeFilter && !t.opt.attributeFilter.includes(attributeName)) continue;
    w.add({ type, target, addedNodes: list(added || []), removedNodes: list(removed || []), attributeName: attributeName || null, oldValue: oldValue ?? null, previousSibling: null, nextSibling: null });
    break;
  }
}
const born = (n) => { if (defs.size && n.nodeType === 1) lift(n, true); };
class Node extends EventTarget {
  constructor(id) { super(); hide(this, '_id', id); }
  get nodeType() { return N.kind(this._id); }
  get nodeName() { return '#document'; }
  get nodeValue() { return null; } set nodeValue(v) {}
  get parentNode() { return wrap(N.parent(this._id)); }
  get parentElement() { const p = this.parentNode; return p instanceof Element ? p : null; }
  get childNodes() { return all(N.kids(this._id)); }
  get firstChild() { return wrap(N.first(this._id)); } get lastChild() { return wrap(N.last(this._id)); }
  get nextSibling() { return wrap(N.next(this._id)); } get previousSibling() { return wrap(N.prev(this._id)); }
  get isConnected() { return N.within(this._id); }
  get ownerDocument() { return this === document ? null : document; }
  get baseURI() { return location.href; }
  get textContent() { return N.textof(this._id); }
  set textContent(v) { const old = watchers.length ? [...this.childNodes] : []; N.settext(this._id, v == null ? '' : String(v)); changed('childList', this, [...this.childNodes], old); }
  hasChildNodes() { return N.first(this._id) >= 0; }
  appendChild(c) { return this.insertBefore(c, null); }
  insertBefore(c, ref) {
    if (!(c instanceof Node)) throw new TypeError('not a Node');
    if (c instanceof DocumentFragment) { for (const k of [...c.childNodes]) this.insertBefore(k, ref); return c; }
    if (ref && ref.parentNode !== this) throw new DOMException('The node before which to insert is not a child of this node.', 'NotFoundError');
    if (c === ref) return c;
    if (c.contains(this)) throw new DOMException('The new child contains the parent.', 'HierarchyRequestError');
    N.insert(this._id, c._id, ref ? ref._id : -1);
    changed('childList', this, [c]); born(c);
    return c;
  }
  removeChild(c) {
    if (!c || c.parentNode !== this) throw new DOMException('The node to be removed is not a child of this node.', 'NotFoundError');
    N.remove(c._id); changed('childList', this, [], [c]);
    if (defs.size) lift(c, false);
    return c;
  }
  replaceChild(n, o) { this.insertBefore(n, o); return this.removeChild(o); }
  cloneNode(deep) { return wrap(N.clone(this._id, !!deep)); }
  contains(o) { for (let n = o; n; n = n.parentNode) if (n === this) return true; return false; }
  getRootNode() { let n = this; while (n.parentNode) n = n.parentNode; return n; }
  isSameNode(o) { return o === this; } isEqualNode(o) { return o === this || !!o && o.outerHTML === this.outerHTML; }
  normalize() {}
  compareDocumentPosition(o) {
    if (o === this) return 0;
    if (this.contains(o)) return 20;
    if (o.contains && o.contains(this)) return 10;
    const up = (n) => { const p = []; for (; n; n = n.parentNode) p.unshift(n); return p; };
    const a = up(this), b = up(o); let i = 0;
    if (a[0] !== b[0]) return 1;
    while (a[i] === b[i]) i++;
    for (let n = a[i]; n; n = n.nextSibling) if (n === b[i]) return 4;
    return 2;
  }
}
Object.assign(Node, { ELEMENT_NODE: 1, TEXT_NODE: 3, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_FRAGMENT_NODE: 11 }); Object.assign(Node.prototype, { ELEMENT_NODE: 1, TEXT_NODE: 3, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_FRAGMENT_NODE: 11, DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_CONTAINED_BY: 16 });
class CharacterData extends Node {
  get data() { return N.data(this._id); } set data(v) { const o = this.data; N.setdata(this._id, v == null ? '' : String(v)); changed('characterData', this, 0, 0, null, o); }
  get nodeValue() { return this.data; } set nodeValue(v) { this.data = v; }
  get textContent() { return this.data; } set textContent(v) { this.data = v; }
  get length() { return this.data.length; }
  appendData(s) { this.data += s; } deleteData(o, n) { const d = this.data; this.data = d.slice(0, o) + d.slice(o + n); } substringData(o, n) { return this.data.substr(o, n); }
}
class Text extends CharacterData {
  constructor(x) { return typeof x === 'number' ? super(x) : document.createTextNode(x ?? ''); }
  get nodeName() { return '#text'; } get wholeText() { return this.data; }
  splitText(o) { const d = this.data, t = document.createTextNode(d.slice(o)); this.data = d.slice(0, o); if (this.parentNode) this.parentNode.insertBefore(t, this.nextSibling); return t; }
}
class Comment extends CharacterData { get nodeName() { return '#comment'; } }

const kebab = (p) => p.startsWith('--') ? p : p.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()).replace(/^(webkit|moz|ms)-/, '-$1-');
const inline = (el) => { const o = {}; for (const d of (el.getAttribute('style') || '').split(';')) { const i = d.indexOf(':'); if (i > 0) o[d.slice(0, i).trim()] = d.slice(i + 1).trim(); } return o; };
function styleOf(el) {
  const set = (n, v, p) => { v = v == null ? '' : String(v); n = n === 'css-float' ? 'float' : n; const o = inline(el); if (v === '') delete o[n]; else o[n] = v + (p === 'important' ? ' !important' : ''); const t = Object.entries(o).map(([k, x]) => `${k}: ${x};`).join(' '); t ? el.setAttribute('style', t) : el.removeAttribute('style'); };
  const fn = {
    setProperty: (n, v, p) => set(n, v, p), getPropertyValue: (n) => (inline(el)[n] || '').replace(/\s*!important$/, ''), getPropertyPriority: (n) => /!important/.test(inline(el)[n] || '') ? 'important' : '',
    removeProperty: (n) => { const v = inline(el)[n] || ''; set(n, ''); return v; }, item: (i) => Object.keys(inline(el))[i] || '',
  };
  return new Proxy(fn, {
    get: (_, p) => typeof p === 'symbol' ? undefined : p in fn ? fn[p] : p === 'cssText' ? el.getAttribute('style') || '' : p === 'length' ? Object.keys(inline(el)).length : fn.getPropertyValue(kebab(p)),
    set: (_, p, v) => { if (p === 'cssText') el.setAttribute('style', v); else set(kebab(p), v); return true; },
    has: (_, p) => typeof p === 'string',
  });
}
class DOMTokenList {
  constructor(el, name) { hide(this, 'e', el); hide(this, 'n', name); }
  get _l() { return (this.e.getAttribute(this.n) || '').split(/\s+/).filter(Boolean); }
  _w(l) { this.e.setAttribute(this.n, l.join(' ')); }
  get length() { return this._l.length; } get value() { return this.e.getAttribute(this.n) || ''; } set value(v) { this.e.setAttribute(this.n, v); }
  item(i) { return this._l[i] || null; } contains(c) { return this._l.includes(c); }
  add(...c) { const l = this._l; const n = c.filter((x) => !l.includes(x)); if (n.length) this._w([...l, ...n]); }
  remove(...c) { const l = this._l, n = l.filter((x) => !c.includes(x)); if (n.length !== l.length) this._w(n); }
  toggle(c, f) { const has = this.contains(c), on = f === undefined ? !has : !!f; if (on !== has) on ? this.add(c) : this.remove(c); return on; }
  replace(a, b) { const l = this._l, i = l.indexOf(a); if (i < 0) return false; l[i] = b; this._w([...new Set(l)]); return true; }
  forEach(f, t) { this._l.forEach(f, t); } [Symbol.iterator]() { return this._l[Symbol.iterator](); } toString() { return this.value; } supports() { return true; }
  entries() { return this._l.entries(); } keys() { return this._l.keys(); } values() { return this._l.values(); }
}
class DOMRect { constructor(x = 0, y = 0, w = 0, h = 0) { Object.assign(this, { x, y, width: w, height: h, left: x, top: y, right: x + w, bottom: y + h }); } toJSON() { return { ...this }; } }
const toNode = (x) => x instanceof Node ? x : document.createTextNode(String(x));
const Parent = (B) => class extends B {
  get children() { return list(this.childNodes.filter((n) => n instanceof Element)); }
  get firstElementChild() { return this.children[0] || null; } get lastElementChild() { const c = this.children; return c[c.length - 1] || null; } get childElementCount() { return this.children.length; }
  append(...a) { a.forEach((x) => this.appendChild(toNode(x))); } prepend(...a) { const f = this.firstChild; a.forEach((x) => this.insertBefore(toNode(x), f)); }
  replaceChildren(...a) { while (this.firstChild) this.removeChild(this.firstChild); this.append(...a); }
  querySelector(s) { return all(N.query(this._id, String(s), false))[0] || null; } querySelectorAll(s) { return all(N.query(this._id, String(s), true)); }
  getElementsByTagName(t) { return this.querySelectorAll(t); } getElementsByClassName(c) { return this.querySelectorAll(String(c).trim().split(/\s+/).map((x) => '.' + CSS.escape(x)).join('')); }
};
class Element extends Parent(Node) {
  get localName() { return N.tag(this._id); } get namespaceURI() { return N.ns(this._id); } get prefix() { return null; }
  get tagName() { const t = this.localName; return this.namespaceURI === HTML ? t.toUpperCase() : t; } get nodeName() { return this.tagName; }
  getAttribute(n) { return N.attr(this._id, String(n)); }
  setAttribute(n, v) { n = String(n); const o = watchers.length || defs.size ? this.getAttribute(n) : null; N.setattr(this._id, n, String(v)); if (watchers.length) changed('attributes', this, 0, 0, n, o); if (defs.size) told(this, n, o, String(v)); }
  removeAttribute(n) { n = String(n); const o = this.getAttribute(n); if (o === null) return; N.delattr(this._id, n); changed('attributes', this, 0, 0, n, o); if (defs.size) told(this, n, o, null); }
  hasAttribute(n) { return this.getAttribute(n) !== null; } toggleAttribute(n, f) { const on = f === undefined ? !this.hasAttribute(n) : f; on ? this.setAttribute(n, '') : this.removeAttribute(n); return on; }
  getAttributeNames() { return N.attrs(this._id).filter((_, i) => i % 2 === 0); } hasAttributes() { return N.attrs(this._id).length > 0; }
  get attributes() { const a = N.attrs(this._id), o = []; for (let i = 0; i < a.length; i += 2) o.push({ name: a[i], localName: a[i], value: a[i + 1], specified: true }); hide(o, 'getNamedItem', (n) => o.find((x) => x.name === n) || null); return list(o); }
  getAttributeNode(n) { return this.attributes.getNamedItem(n); }
  getAttributeNS(_, n) { return this.getAttribute(n); } setAttributeNS(_, n, v) { this.setAttribute(n, v); } removeAttributeNS(_, n) { this.removeAttribute(n); } hasAttributeNS(_, n) { return this.hasAttribute(n); }
  get id() { return this.getAttribute('id') || ''; } set id(v) { this.setAttribute('id', v); }
  get className() { return this.getAttribute('class') || ''; } set className(v) { this.setAttribute('class', v); }
  get classList() { return this._cl || (hide(this, '_cl', new DOMTokenList(this, 'class')), this._cl); } set classList(v) { this.className = v; }
  get slot() { return this.getAttribute('slot') || ''; }
  get innerHTML() { return N.html(this._id); }
  set innerHTML(v) { const old = watchers.length || defs.size ? [...this.childNodes] : []; N.sethtml(this._id, v == null ? '' : String(v)); changed('childList', this, watchers.length ? [...this.childNodes] : [], old); if (defs.size) { old.forEach((n) => lift(n, false)); [...this.childNodes].forEach((n) => lift(n, true)); } }
  get outerHTML() { return N.outer(this._id); } set outerHTML(v) { const t = document.createElement('div'); t.innerHTML = v; this.replaceWith(...t.childNodes); }
  insertAdjacentHTML(w, h) { const t = document.createElement(this.localName === 'body' ? 'div' : w === 'beforebegin' || w === 'afterend' ? (this.parentElement || this).localName : this.localName); t.innerHTML = h; this._put(w, [...t.childNodes]); }
  insertAdjacentElement(w, e) { this._put(w, [e]); return e; } insertAdjacentText(w, s) { this._put(w, [document.createTextNode(s)]); }
  _put(w, l) { w = w.toLowerCase(); w === 'beforebegin' ? this.before(...l) : w === 'afterbegin' ? this.prepend(...l) : w === 'beforeend' ? this.append(...l) : this.after(...l); }
  matches(s) { return N.matches(this._id, s); } webkitMatchesSelector(s) { return this.matches(s); } closest(s) { return wrap(N.closest(this._id, s)); }
  getBoundingClientRect() { return new DOMRect(...N.rect(this._id)); } getClientRects() { return [this.getBoundingClientRect()]; }
  get clientWidth() { return Math.round(N.rect(this._id)[2]); } get clientHeight() { return Math.round(N.rect(this._id)[3]); } get clientTop() { return 0; } get clientLeft() { return 0; }
  get scrollTop() { return N.scrolled(this._id)[1]; } set scrollTop(v) { N.scroll(this._id, this.scrollLeft, +v); } get scrollLeft() { return N.scrolled(this._id)[0]; } set scrollLeft(v) { N.scroll(this._id, +v, this.scrollTop); }
  get scrollHeight() { return Math.max(this.clientHeight, Math.round(N.scrolled(this._id)[3])); } get scrollWidth() { return Math.max(this.clientWidth, Math.round(N.scrolled(this._id)[2])); }
  scrollTo(x, y) { if (typeof x === 'object') { y = x.top; x = x.left; } N.scroll(this._id, x ?? this.scrollLeft, y ?? this.scrollTop); } scrollBy(x, y) { if (typeof x === 'object') { y = x.top; x = x.left; } this.scrollTo(this.scrollLeft + (x || 0), this.scrollTop + (y || 0)); }
  scroll(...a) { this.scrollTo(...a); } scrollIntoView() { N.into(this._id); }
  setPointerCapture() {} releasePointerCapture() {} hasPointerCapture() { return false; } requestFullscreen() { return Promise.reject(new Error('not supported')); }
  animate() { return { finished: Promise.resolve(), cancel() {}, finish() {}, play() {}, pause() {}, addEventListener() {}, onfinish: null, currentTime: 0 }; } getAnimations() { return []; } checkVisibility() { const r = N.rect(this._id); return r[2] > 0 && r[3] > 0; }
  attachShadow() { const s = document.createElement('x-shadow'); s.setAttribute('style', 'display:contents'); while (this.firstChild) s.appendChild(this.firstChild); this.appendChild(s); hide(this, 'shadowRoot', s); hide(s, 'host', this); s.adoptedStyleSheets = []; return s; }
  get shadowRoot() { return null; }
}
for (const m of ['before', 'after', 'replaceWith', 'remove']) for (const C of [Element, CharacterData]) C.prototype[m] = {
  before(...a) { const p = this.parentNode; if (p) a.forEach((x) => p.insertBefore(toNode(x), this)); }, after(...a) { const p = this.parentNode, n = this.nextSibling; if (p) a.forEach((x) => p.insertBefore(toNode(x), n)); },
  replaceWith(...a) { const p = this.parentNode, n = this.nextSibling; if (p) { p.removeChild(this); a.forEach((x) => p.insertBefore(toNode(x), n)); } }, remove() { const p = this.parentNode; if (p) p.removeChild(this); },
}[m];
for (const C of [Element, CharacterData]) Object.defineProperties(C.prototype, {
  nextElementSibling: { get() { let n = this.nextSibling; while (n && !(n instanceof Element)) n = n.nextSibling; return n; } }, previousElementSibling: { get() { let n = this.previousSibling; while (n && !(n instanceof Element)) n = n.previousSibling; return n; } },
});
const HTML = 'http://www.w3.org/1999/xhtml';
let rising = null;
class HTMLElement extends Element {
  constructor(id) {
    if (typeof id === 'number') return super(id);
    if (rising) { const n = rising; rising = null; super(n._id); Object.setPrototypeOf(n, new.target.prototype); return n; }
    super(N.make([...defs].find(([, c]) => c === new.target)?.[0] || 'div', '')); nodes.set(this._id, this);
  }
  get style() { return this._st || (hide(this, '_st', styleOf(this)), this._st); } set style(v) { this.setAttribute('style', v); }
  get dataset() {
    const e = this, k = (p) => 'data-' + p.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());
    return new Proxy({}, { get: (_, p) => typeof p === 'symbol' ? undefined : e.getAttribute(k(p)) ?? undefined, set: (_, p, v) => (e.setAttribute(k(p), v), true), has: (_, p) => e.hasAttribute(k(p)), deleteProperty: (_, p) => (e.removeAttribute(k(p)), true),
      ownKeys: () => e.getAttributeNames().filter((n) => n.startsWith('data-')).map((n) => n.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase())), getOwnPropertyDescriptor: (_, p) => ({ value: e.getAttribute(k(p)), configurable: true, enumerable: true }) });
  }
  get innerText() { return this.textContent; } set innerText(v) { this.textContent = v; }
  get offsetWidth() { return this.clientWidth; } get offsetHeight() { return this.clientHeight; } get offsetParent() { return N.rect(this._id)[2] || N.rect(this._id)[3] ? document.body : null; }
  get offsetTop() { return Math.round(N.rect(this._id)[1] + G.scrollY); } get offsetLeft() { return Math.round(N.rect(this._id)[0] + G.scrollX); }
  focus() { if (N.focus(this._id)) { fire(this, new kinds.FocusEvent('focus')); fire(this, new kinds.FocusEvent('focusin', { bubbles: true })); } } blur() { if (document.activeElement === this) { N.blur(); fire(this, new kinds.FocusEvent('blur')); fire(this, new kinds.FocusEvent('focusout', { bubbles: true })); } }
  click() { if (!this.disabled && fire(this, new PointerEvent('click', { bubbles: true, cancelable: true, detail: 1 }))) N.click(this._id); }
  get isContentEditable() { return this.getAttribute('contenteditable') === 'true'; } get tabIndex() { return +(this.getAttribute('tabindex') ?? -1); } set tabIndex(v) { this.setAttribute('tabindex', v); }
}
const make = (id) => {
  const k = N.kind(id);
  if (k === 3) return new Text(id);
  if (k === 8) return new Comment(id);
  if (k === 9) return document;
  const tag = N.tag(id);
  if (tag === 'x-fragment') return new DocumentFragment(id);
  if (N.ns(id) !== HTML) return new SVGElement(id);
  return new (tags[tag] || HTMLElement)(id);
};
class SVGElement extends Element { get style() { return this._st || (hide(this, '_st', styleOf(this)), this._st); } get dataset() { return {}; } focus() {} blur() {} get className() { return { baseVal: this.getAttribute('class') || '' }; } set className(v) { this.setAttribute('class', v); } getBBox() { return new DOMRect(0, 0, N.rect(this._id)[2], N.rect(this._id)[3]); } get ownerSVGElement() { return this.closest('svg'); } }
class DocumentFragment extends Parent(Node) { constructor(id) { super(typeof id === 'number' ? id : N.make('x-fragment', '')); if (typeof id !== 'number') nodes.set(this._id, this); } get nodeType() { return 11; } get nodeName() { return '#document-fragment'; } getElementById(i) { return this.querySelector('#' + CSS.escape(i)); } get isConnected() { return false; } }

// Attributes that are also properties: s = text, b = yes or no, n = number, u = address.
const reflect = (C, spec) => spec.split(' ').forEach((x) => {
  const [t, name, attr = name.toLowerCase()] = x.split(':');
  Object.defineProperty(C.prototype, name, { configurable: true,
    get() { const v = this.getAttribute(attr); return t === 'b' ? v !== null : t === 'n' ? +(v || 0) : t === 'u' ? (v ? (N.url(v, location.href) || [v])[0] : '') : v || ''; },
    set(v) { t === 'b' ? this.toggleAttribute(attr, !!v) : v == null && t !== 's' ? this.removeAttribute(attr) : this.setAttribute(attr, v); } });
});
reflect(HTMLElement, 's:title s:lang s:dir b:hidden s:role s:accessKey b:autofocus s:nonce s:contentEditable b:inert s:popover');
const tags = {}, ifaces = {};
const el = (names, iface, spec, extra) => { const C = { [iface]: class extends HTMLElement {} }[iface]; if (spec) reflect(C, spec); if (extra) Object.defineProperties(C.prototype, Object.getOwnPropertyDescriptors(extra)); names.split(' ').forEach((n) => { tags[n] = C; }); return ifaces[iface] = C; };
const link = { get _u() { return N.url(this.getAttribute('href') || '', location.href) || []; }, get protocol() { return this._u[1] || ':'; }, get host() { return this._u[4] || ''; }, get hostname() { return this._u[5] || ''; }, get port() { return this._u[6] || ''; }, get pathname() { return this._u[7] || ''; }, get search() { return this._u[8] || ''; }, get hash() { return this._u[9] || ''; }, get origin() { return this._u[10] || ''; }, toString() { return this.href; } };
el('a area', 'HTMLAnchorElement', 'u:href s:target s:rel s:download s:type s:hreflang', { ...{}, ...Object.create(null) }); Object.defineProperties(ifaces.HTMLAnchorElement.prototype, Object.getOwnPropertyDescriptors(link)); Object.defineProperty(ifaces.HTMLAnchorElement.prototype, 'text', { get() { return this.textContent; } });
el('img', 'HTMLImageElement', 'u:src s:alt s:srcset s:sizes n:width n:height s:loading s:decoding s:crossOrigin', { get complete() { return true; }, get naturalWidth() { return this.clientWidth || 1; }, get naturalHeight() { return this.clientHeight || 1; }, get currentSrc() { return this.src; }, decode() { return Promise.resolve(); } });
const field = { get form() { return this.closest('form'); }, get labels() { return this.id ? document.querySelectorAll(`label[for="${CSS.escape(this.id)}"]`) : list([]); }, checkValidity() { return !(this.required && !this.value); }, reportValidity() { return this.checkValidity(); }, setCustomValidity() {}, get validity() { return { valid: this.checkValidity() }; }, get willValidate() { return true; }, get validationMessage() { return ''; }, select() {}, setSelectionRange() {}, get selectionStart() { return this.value.length; }, set selectionStart(v) {}, get selectionEnd() { return this.value.length; }, set selectionEnd(v) {} };
el('input', 'HTMLInputElement', 's:name s:placeholder b:disabled b:required b:readOnly s:min s:max s:step s:pattern s:accept b:multiple s:autocomplete n:size s:inputMode s:defaultValue:value b:defaultChecked:checked s:list', { ...{} });
Object.defineProperties(ifaces.HTMLInputElement.prototype, { ...Object.getOwnPropertyDescriptors(field), ...Object.getOwnPropertyDescriptors({
  get type() { return (this.getAttribute('type') || 'text').toLowerCase(); }, set type(v) { this.setAttribute('type', v); }, get value() { return N.value(this._id) ?? (this.type === 'checkbox' || this.type === 'radio' ? this.getAttribute('value') ?? 'on' : this.getAttribute('value') || ''); }, set value(v) { N.setvalue(this._id, v == null ? '' : String(v)); },
  get checked() { return N.checked(this._id); }, set checked(v) { N.setchecked(this._id, !!v); }, get valueAsNumber() { return parseFloat(this.value); }, get files() { return list([]); }, get indeterminate() { return !!this._ind; }, set indeterminate(v) { hide(this, '_ind', !!v); }, stepUp() { this.value = +this.value + (+this.step || 1); }, stepDown() { this.value = +this.value - (+this.step || 1); } }) });
el('textarea', 'HTMLTextAreaElement', 's:name s:placeholder b:disabled b:required b:readOnly n:rows n:cols n:maxLength s:wrap'); Object.defineProperties(ifaces.HTMLTextAreaElement.prototype, { ...Object.getOwnPropertyDescriptors(field), ...Object.getOwnPropertyDescriptors({ get type() { return 'textarea'; }, get value() { return N.value(this._id) ?? this.textContent; }, set value(v) { N.setvalue(this._id, v == null ? '' : String(v)); }, get defaultValue() { return this.textContent; }, set defaultValue(v) { this.textContent = v; } }) });
el('option', 'HTMLOptionElement', 'b:disabled b:defaultSelected:selected s:label', { get value() { return this.getAttribute('value') ?? this.textContent.trim(); }, set value(v) { this.setAttribute('value', v); }, get text() { return this.textContent.trim(); }, set text(v) { this.textContent = v; }, get index() { const s = this.closest('select'); return s ? [...s.options].indexOf(this) : 0; },
  get selected() { return this._sel ?? this.hasAttribute('selected'); }, set selected(v) { const s = this.closest('select'); if (v && s && !s.multiple) for (const o of s.options) hide(o, '_sel', false); hide(this, '_sel', !!v); } });
el('select', 'HTMLSelectElement', 's:name b:disabled b:required b:multiple n:size'); Object.defineProperties(ifaces.HTMLSelectElement.prototype, { ...Object.getOwnPropertyDescriptors(field), ...Object.getOwnPropertyDescriptors({ get type() { return this.multiple ? 'select-multiple' : 'select-one'; }, get options() { return this.querySelectorAll('option'); }, get length() { return this.options.length; }, get selectedOptions() { return list(this.options.filter((o) => o.selected)); },
  get selectedIndex() { const o = this.options, i = o.findIndex((x) => x.selected); return i < 0 && o.length && !this.multiple ? 0 : i; }, set selectedIndex(i) { this.options.forEach((o, k) => hide(o, '_sel', k === i)); }, get value() { const o = this.options[this.selectedIndex]; return o ? o.value : ''; }, set value(v) { this.options.forEach((o) => hide(o, '_sel', o.value === String(v))); }, add(o) { this.appendChild(o); } }) });
el('button', 'HTMLButtonElement', 's:name b:disabled s:value s:formAction'); Object.defineProperties(ifaces.HTMLButtonElement.prototype, { form: { get() { return this.closest('form'); } }, type: { get() { return this.getAttribute('type') || 'submit'; }, set(v) { this.setAttribute('type', v); } } });
el('form', 'HTMLFormElement', 's:name s:method s:target s:enctype b:noValidate', { get action() { return N.url(this.getAttribute('action') || location.href, location.href)?.[0] || ''; }, set action(v) { this.setAttribute('action', v); }, get elements() { return this.querySelectorAll('input,select,textarea,button'); }, get length() { return this.elements.length; }, checkValidity() { return true; }, reportValidity() { return true; }, submit() { N.submit(this._id); }, requestSubmit() { if (fire(this, new kinds.SubmitEvent('submit', { bubbles: true, cancelable: true }))) N.submit(this._id); }, reset() { for (const e of this.elements) { if ('defaultValue' in e) e.value = e.defaultValue; if ('checked' in e) e.checked = e.defaultChecked; } fire(this, new Event('reset', { bubbles: true })); } });
el('label', 'HTMLLabelElement', 's:htmlFor:for', { get control() { return this.htmlFor ? document.getElementById(this.htmlFor) : this.querySelector('input,select,textarea'); } });
el('script', 'HTMLScriptElement', 'u:src s:type b:async b:defer s:crossOrigin b:noModule s:integrity', { get text() { return this.textContent; }, set text(v) { this.textContent = v; } });
el('link', 'HTMLLinkElement', 'u:href s:rel s:media s:as s:type s:crossOrigin b:disabled', { get relList() { return new DOMTokenList(this, 'rel'); }, get sheet() { return null; } }); el('style', 'HTMLStyleElement', 's:media s:type', { get sheet() { const e = this; return { cssRules: [], insertRule(r) { e.textContent += '\n' + r; return 0; }, deleteRule() {}, ownerNode: e }; } });
el('template', 'HTMLTemplateElement', '', { get content() { if (!this._c) { hide(this, '_c', new DocumentFragment()); const t = N.template(this._id); (t < 0 ? this.childNodes : all(N.kids(t))).forEach((k) => this._c.appendChild(k)); } return this._c; } });
el('canvas', 'HTMLCanvasElement', 'n:width n:height', { getContext() { return null; }, toDataURL() { return 'data:,'; } }); el('video audio', 'HTMLMediaElement', 'u:src b:controls b:loop b:muted b:autoplay s:preload s:poster', { play() { return Promise.resolve(); }, pause() {}, load() {}, canPlayType() { return ''; }, get paused() { return true; }, currentTime: 0, duration: NaN, volume: 1 });
el('iframe', 'HTMLIFrameElement', 'u:src s:name s:allow s:sandbox', { get contentWindow() { return null; }, get contentDocument() { return null; } }); el('dialog', 'HTMLDialogElement', 'b:open', { show() { this.open = true; }, showModal() { this.open = true; }, close(v) { this.open = false; if (v !== undefined) this.returnValue = v; fire(this, new Event('close')); }, returnValue: '' });
el('details', 'HTMLDetailsElement', 'b:open'); el('meta', 'HTMLMetaElement', 's:name s:content s:httpEquiv:http-equiv'); el('html', 'HTMLHtmlElement'); el('head', 'HTMLHeadElement'); el('body', 'HTMLBodyElement'); el('div', 'HTMLDivElement'); el('span', 'HTMLSpanElement'); el('p', 'HTMLParagraphElement'); el('ul', 'HTMLUListElement'); el('ol', 'HTMLOListElement', 'n:start'); el('li', 'HTMLLIElement', 'n:value'); el('h1 h2 h3 h4 h5 h6', 'HTMLHeadingElement'); el('table', 'HTMLTableElement', '', { get rows() { return this.querySelectorAll('tr'); }, get tBodies() { return this.querySelectorAll('tbody'); } }); el('tr', 'HTMLTableRowElement', '', { get cells() { return this.querySelectorAll('td,th'); } }); el('td th', 'HTMLTableCellElement', 'n:colSpan n:rowSpan'); el('progress', 'HTMLProgressElement', 'n:value n:max'); el('fieldset', 'HTMLFieldSetElement', 'b:disabled'); el('slot', 'HTMLSlotElement', 's:name', { assignedNodes() { return []; }, assignedElements() { return []; } });
withHandlers(HTMLElement.prototype); withHandlers(SVGElement.prototype);

// ---- custom elements ----
const defs = new Map(), waiting = new Map(), up = Symbol('up');
function raise(n) { const C = defs.get(n.localName); if (!C || n[up]) return; hide(n, up, true); rising = n; try { new C(); } catch (e) { report(e); } rising = null; for (const a of C.observedAttributes || []) { const v = n.getAttribute(a); if (v !== null) told(n, a, null, v); } }
function lift(n, on) { if (!(n instanceof Element)) return; if (n.localName.includes('-')) { if (on) raise(n); if (n[up] && (!on || n.isConnected)) { const f = on ? n.connectedCallback : n.disconnectedCallback; if (f) try { f.call(n); } catch (e) { report(e); } } } for (const c of n.children) lift(c, on); }
function told(n, a, o, v) { if (n[up] && n.attributeChangedCallback && (n.constructor.observedAttributes || []).includes(a)) try { n.attributeChangedCallback(a, o, v, null); } catch (e) { report(e); } }
const customElements = { define(name, C) { if (defs.has(name)) return; defs.set(name, C); document.querySelectorAll(name).forEach((n) => lift(n, true)); (waiting.get(name) || []).forEach((f) => f(C)); }, get: (n) => defs.get(n), whenDefined: (n) => defs.has(n) ? Promise.resolve(defs.get(n)) : new Promise((f) => waiting.set(n, [...(waiting.get(n) || []), f])), upgrade(n) { lift(n, true); } };

// ---- document ----
class Document extends Parent(Node) {
  get nodeType() { return 9; } get parentNode() { return null; } get documentElement() { return this.querySelector('html'); } get head() { return this.querySelector('head'); } get body() { return this.querySelector('body'); }
  get title() { const t = this.querySelector('title'); return t ? t.textContent.trim() : ''; } set title(v) { let t = this.querySelector('title'); if (!t) this.head.appendChild(t = this.createElement('title')); t.textContent = v; }
  createElement(t, o) { const n = wrap(N.make(String(t).toLowerCase(), '')); if (defs.size && n.localName.includes('-')) raise(n); return n; } createElementNS(ns, t) { return wrap(N.make(String(t), ns && ns !== HTML ? ns : '')); }
  createTextNode(s) { return wrap(N.text(String(s))); } createComment(s) { return wrap(N.comment(String(s))); } createDocumentFragment() { return new DocumentFragment(); }
  createEvent(k) { return new (kinds[k] || kinds[k.replace(/s$/, '')] || Event)(''); } createRange() { return { setStart() {}, setEnd() {}, collapse() {}, selectNodeContents() {}, selectNode() {}, cloneRange() { return this; }, getBoundingClientRect: () => new DOMRect(), getClientRects: () => [], commonAncestorContainer: this.body, createContextualFragment: (h) => { const t = this.createElement('template'); t.innerHTML = h; const f = new DocumentFragment(); [...t.content.childNodes].forEach((k) => f.appendChild(k)); return f; } }; }
  createTreeWalker(root, what = -1, filter) { const l = []; const go = (n) => { for (const c of n.childNodes) { if (what === -1 || what & (1 << (c.nodeType - 1))) { const f = filter && (filter.acceptNode || filter); if (!f || f(c) === 1) l.push(c); } go(c); } }; go(root); let i = -1; return { root, get currentNode() { return l[i] || root; }, set currentNode(n) { i = l.indexOf(n); }, nextNode: () => l[++i] || null }; }
  getElementById(i) { return wrap(N.byid(String(i))); } getElementsByName(n) { return this.querySelectorAll(`[name="${CSS.escape(n)}"]`); } elementFromPoint(x, y) { return wrap(N.at(x, y)); } elementsFromPoint(x, y) { const e = this.elementFromPoint(x, y); return e ? [e] : []; }
  importNode(n, d) { return n.nodeType === 11 ? (() => { const f = new DocumentFragment(); n.childNodes.forEach((k) => f.appendChild(k.cloneNode(d))); return f; })() : n.cloneNode(d); } adoptNode(n) { return n; } get readyState() { return state; }
  get cookie() { return N.cookie(); } set cookie(v) { N.setcookie(String(v)); } get URL() { return location.href; } get documentURI() { return location.href; } get location() { return location; } set location(v) { location.href = v; } get domain() { return location.hostname; } get referrer() { return ''; }
  get defaultView() { return G; } get activeElement() { return wrap(N.active()) || this.body; } hasFocus() { return true; } get visibilityState() { return 'visible'; } get hidden() { return false; } get compatMode() { return 'CSS1Compat'; } get characterSet() { return 'UTF-8'; } get contentType() { return 'text/html'; } get currentScript() { return running; }
  get forms() { return this.querySelectorAll('form'); } get images() { return this.querySelectorAll('img'); } get links() { return this.querySelectorAll('a[href]'); } get scripts() { return this.querySelectorAll('script'); } get styleSheets() { return list(this.querySelectorAll('style').map((s) => s.sheet)); } get scrollingElement() { return this.documentElement; }
  write(...h) { this.body.insertAdjacentHTML('beforeend', h.join('')); } writeln(...h) { this.write(...h, '\n'); } open() {} close() {} execCommand() { return false; } getSelection() { return G.getSelection(); } startViewTransition(f) { const p = Promise.resolve().then(typeof f === 'function' ? f : f && f.update); return { finished: p, ready: p, updateCallbackDone: p, skipTransition() {} }; }
  get fonts() { return { ready: Promise.resolve(), load: () => Promise.resolve([]), check: () => true, add() {}, addEventListener() {} }; } get implementation() { return { hasFeature: () => true, createHTMLDocument: () => { const h = this.createElement('html'), b = this.createElement('body'); h.appendChild(b); return { body: b, documentElement: h, createElement: (t) => this.createElement(t), querySelector: (s) => h.querySelector(s) }; } }; }
}
let state = 'loading', running = null;
const document = new Document(N.root()); nodes.set(document._id, document); withHandlers(Document.prototype);

// ---- addresses, history, storage ----
const part = (i) => function () { return (N.url(this.href, this.href) || [])[i] || ''; };
const location = { get href() { return N.here(); }, set href(v) { N.go(String(v)); }, assign(v) { N.go(String(v)); }, replace(v) { N.go(String(v)); }, reload() { N.go(N.here()); }, toString() { return N.here(); }, ancestorOrigins: [] };
[['protocol', 1], ['host', 4], ['hostname', 5], ['port', 6], ['pathname', 7], ['search', 8], ['hash', 9], ['origin', 10]].forEach(([k, i]) => Object.defineProperty(location, k, { enumerable: true, get: part(i), set(v) { const u = new URL(N.here()); u[k] = v; if (k === 'hash') { N.move(u.href); fire(G, new kinds.HashChangeEvent('hashchange')); } else N.go(u.href); } }));
let past = [{ s: null, u: N.here() }], at = 0;
const history = { get length() { return past.length; }, get state() { return past[at].s; }, scrollRestoration: 'auto', pushState(s, _, u) { if (u != null) N.move(new URL(u, N.here()).href); past = past.slice(0, ++at); past.push({ s, u: N.here() }); }, replaceState(s, _, u) { if (u != null) N.move(new URL(u, N.here()).href); past[at] = { s, u: N.here() }; }, go(n) { const p = past[at + (n || 0)]; if (!p) return; at += n; N.move(p.u); later(() => fire(G, new kinds.PopStateEvent('popstate', { state: p.s })), 0); }, back() { this.go(-1); }, forward() { this.go(1); } };
class URLSearchParams {
  constructor(i) { hide(this, 'l', []); if (typeof i === 'string') i.replace(/^\?/, '').split('&').filter(Boolean).forEach((p) => { const [k, ...v] = p.split('='); this.l.push([dec(k), dec(v.join('='))]); }); else if (i && i[Symbol.iterator]) for (const [k, v] of i) this.l.push([String(k), String(v)]); else if (i) for (const k in i) this.l.push([k, String(i[k])]); }
  get(k) { const f = this.l.find((x) => x[0] === k); return f ? f[1] : null; } getAll(k) { return this.l.filter((x) => x[0] === k).map((x) => x[1]); } has(k) { return this.l.some((x) => x[0] === k); } set(k, v) { const i = this.l.findIndex((x) => x[0] === k); this.l = this.l.filter((x, j) => x[0] !== k || j === i); i < 0 ? this.l.push([k, String(v)]) : this.l[i][1] = String(v); this.u && this.u(); }
  append(k, v) { this.l.push([k, String(v)]); this.u && this.u(); } delete(k) { this.l = this.l.filter((x) => x[0] !== k); this.u && this.u(); } forEach(f) { this.l.forEach(([k, v]) => f(v, k, this)); } sort() { this.l.sort((a, b) => a[0] < b[0] ? -1 : 1); } get size() { return this.l.length; }
  keys() { return this.l.map((x) => x[0])[Symbol.iterator](); } values() { return this.l.map((x) => x[1])[Symbol.iterator](); } entries() { return this.l.map((x) => [...x])[Symbol.iterator](); } [Symbol.iterator]() { return this.entries(); } toString() { return this.l.map(([k, v]) => enc(k) + '=' + enc(v)).join('&'); }
}
const enc = (s) => encodeURIComponent(s).replace(/%20/g, '+'), dec = (s) => { try { return decodeURIComponent(s.replace(/\+/g, ' ')); } catch { return s; } };
class URL {
  constructor(u, b) { const p = N.url(String(u), b === undefined ? '' : String(b)); if (!p) throw new TypeError(`Invalid URL: ${u}`); hide(this, 'p', p); }
  get searchParams() { if (!this._q) { hide(this, '_q', new URLSearchParams(this.search)); hide(this._q, 'u', () => { this.search = this._q.toString(); }); } return this._q; }
  toString() { return this.href; } toJSON() { return this.href; } static canParse(u, b) { return !!N.url(String(u), b === undefined ? '' : String(b)); } static createObjectURL() { return 'blob:null'; } static revokeObjectURL() {}
}
['href', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin'].forEach((k, i) => Object.defineProperty(URL.prototype, k, { get() { return this.p[i]; }, set(v) { const p = N.seturl(this.p[0], k, String(v)); if (p) this.p = p; } }));
const store = (kind) => new Proxy({ getItem: (k) => N.load(kind, String(k)), setItem: (k, v) => N.keep(kind, String(k), String(v)), removeItem: (k) => N.keep(kind, String(k), null), clear: () => N.keys(kind).forEach((k) => N.keep(kind, k, null)), key: (i) => N.keys(kind)[i] ?? null }, {
  get: (t, p) => typeof p === 'symbol' ? undefined : p in t ? t[p] : p === 'length' ? N.keys(kind).length : N.load(kind, p) ?? undefined, set: (_, p, v) => (N.keep(kind, String(p), String(v)), true), deleteProperty: (_, p) => (N.keep(kind, String(p), null), true), has: (t, p) => p in t || N.load(kind, String(p)) !== null, ownKeys: () => N.keys(kind), getOwnPropertyDescriptor: (_, p) => ({ value: N.load(kind, String(p)), configurable: true, enumerable: true }) });

// ---- time ----
let timers = [], ids = 0, frames = [];
const later = (f, ms, args, every) => { const id = ++ids; timers.push({ id, f, args: args || [], at: now() + Math.max(+ms || 0, 0), every: every ? Math.max(+ms || 0, 4) : 0 }); return id; };
const clear = (id) => { timers = timers.filter((t) => t.id !== id); };
function tick() {
  const t = now(), due = timers.filter((x) => x.at <= t).sort((a, b) => a.at - b.at || a.id - b.id);
  for (const x of due) { if (!timers.includes(x)) continue; if (x.every) x.at = Math.max(x.at + x.every, t); else clear(x.id); try { typeof x.f === 'function' ? x.f(...x.args) : (0, eval)(String(x.f)); } catch (e) { report(e); } }
  if (frames.length) { const l = frames; frames = []; for (const f of l) try { f.f(t); } catch (e) { report(e); } }
  return frames.length ? now() + 16 : timers.reduce((m, x) => Math.min(m, x.at), Infinity);
}
const next = () => frames.length ? now() + 16 : timers.reduce((m, x) => Math.min(m, x.at), Infinity);
class MessagePort extends EventTarget { postMessage(d) { const o = this.o; later(() => { const e = new kinds.MessageEvent('message', { data: d }); if (o.onmessage) try { o.onmessage(e); } catch (x) { report(x); } fire(o, e); }, 0); } start() {} close() {} }
class MessageChannel { constructor() { const a = new MessagePort(), b = new MessagePort(); hide(a, 'o', b); hide(b, 'o', a); this.port1 = a; this.port2 = b; } }

// ---- network ----
class Headers { constructor(i) { hide(this, 'm', new Map()); if (i) for (const [k, v] of i instanceof Headers || Array.isArray(i) ? i : Object.entries(i)) this.append(k, v); } append(k, v) { this.m.set(k.toLowerCase(), String(v)); } set(k, v) { this.append(k, v); } get(k) { return this.m.get(k.toLowerCase()) ?? null; } has(k) { return this.m.has(k.toLowerCase()); } delete(k) { this.m.delete(k.toLowerCase()); } forEach(f) { this.m.forEach((v, k) => f(v, k, this)); } entries() { return this.m.entries(); } keys() { return this.m.keys(); } values() { return this.m.values(); } [Symbol.iterator]() { return this.m.entries(); } }
class Response { constructor(b, i = {}) { hide(this, 'b', b ?? ''); this.status = i.status ?? 200; this.statusText = i.statusText || ''; this.ok = this.status >= 200 && this.status < 300; this.headers = new Headers(i.headers); this.url = i.url || ''; this.redirected = false; this.type = 'basic'; this.bodyUsed = false; this.body = null; } text() { this.bodyUsed = true; return Promise.resolve(String(this.b)); } json() { return this.text().then(JSON.parse); } blob() { return this.text().then((t) => new Blob([t])); } arrayBuffer() { return this.text().then((t) => new TextEncoder().encode(t).buffer); } clone() { return new Response(this.b, this); } static json(d, i) { return new Response(JSON.stringify(d), i); } }
class Request { constructor(u, i = {}) { this.url = u instanceof Request ? u.url : new URL(u, location.href).href; this.method = (i.method || u.method || 'GET').toUpperCase(); this.headers = new Headers(i.headers || u.headers); this.body = i.body ?? u.body ?? null; this.signal = i.signal; } }
const bodyOf = (b, h) => { if (b == null) return ''; if (b instanceof URLSearchParams) { if (!h.has('content-type')) h.set('content-type', 'application/x-www-form-urlencoded'); return b.toString(); } if (b instanceof FormData) { h.set('content-type', 'application/x-www-form-urlencoded'); return new URLSearchParams(b.l).toString(); } if (typeof b === 'string' && !h.has('content-type')) h.set('content-type', 'text/plain;charset=UTF-8'); return String(b); };
const fetch = (u, i) => new Promise((ok, no) => { const r = new Request(u, i); if (r.signal && r.signal.aborted) return no(r.signal.reason); const b = bodyOf(r.body, r.headers); later(() => { try { const a = N.fetch(r.method, r.url, b, [...r.headers].flat()); ok(new Response(a[3], { status: a[0], url: a[2], headers: { 'content-type': a[1] } })); } catch (e) { no(new TypeError('Failed to fetch: ' + (e.message || e))); } }, 0); });
class XMLHttpRequest extends EventTarget { constructor() { super(); this.readyState = 0; this.status = 0; this.statusText = ''; this.responseText = ''; this.response = ''; this.responseType = ''; this.responseURL = ''; hide(this, 'h', new Headers()); hide(this, 'r', new Headers()); this.upload = new EventTarget(); } open(m, u, a = true) { this.m = m.toUpperCase(); this.u = new URL(u, location.href).href; this.a = a; this.readyState = 1; } setRequestHeader(k, v) { this.h.set(k, v); } getResponseHeader(k) { return this.r.get(k); } getAllResponseHeaders() { return [...this.r].map(([k, v]) => `${k}: ${v}\r\n`).join(''); } abort() {} overrideMimeType() {} send(b) { const go = () => { let ev = 'load'; try { const a = N.fetch(this.m, this.u, bodyOf(b, this.h), [...this.h].flat()); this.status = a[0]; this.r = new Headers({ 'content-type': a[1] }); this.responseURL = a[2]; this.responseText = a[3]; this.response = this.responseType === 'json' ? JSON.parse(a[3] || 'null') : a[3]; } catch { ev = 'error'; } this.readyState = 4; for (const t of ['readystatechange', ev, 'loadend']) { const e = new kinds.ProgressEvent(t); fire(this, e); } }; this.a ? later(go, 0) : go(); } }
Object.assign(XMLHttpRequest, { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 }); withHandlers(XMLHttpRequest.prototype); ['loadend', 'readystatechange', 'loadstart', 'progress', 'timeout'].forEach((n) => Object.defineProperty(XMLHttpRequest.prototype, 'on' + n, { get() { return handler(this, n); }, set(f) { if (!this[ON]) hide(this, ON, {}); this[ON][n] = f; } }));
class FormData { constructor(f) { hide(this, 'l', []); if (f) for (const e of f.elements) if (e.name && !e.disabled && (!/^(checkbox|radio)$/.test(e.type) || e.checked) && !/^(submit|button|reset)$/.test(e.type)) this.l.push([e.name, e.value]); } append(k, v) { this.l.push([k, v]); } set(k, v) { this.delete(k); this.append(k, v); } get(k) { const f = this.l.find((x) => x[0] === k); return f ? f[1] : null; } getAll(k) { return this.l.filter((x) => x[0] === k).map((x) => x[1]); } has(k) { return this.l.some((x) => x[0] === k); } delete(k) { this.l = this.l.filter((x) => x[0] !== k); } forEach(f) { this.l.forEach(([k, v]) => f(v, k)); } entries() { return this.l[Symbol.iterator](); } keys() { return this.l.map((x) => x[0])[Symbol.iterator](); } [Symbol.iterator]() { return this.entries(); } }
class Blob { constructor(p = [], o = {}) { hide(this, 't', p.map(String).join('')); this.type = o.type || ''; this.size = this.t.length; } text() { return Promise.resolve(this.t); } slice(a, b) { return new Blob([this.t.slice(a, b)]); } }
class AbortSignal extends EventTarget { constructor() { super(); this.aborted = false; this.reason = undefined; } throwIfAborted() { if (this.aborted) throw this.reason; } static timeout(ms) { const c = new AbortController(); later(() => c.abort(new DOMException('timeout', 'TimeoutError')), ms); return c.signal; } static abort(r) { const c = new AbortController(); c.abort(r); return c.signal; } }
class AbortController { constructor() { this.signal = new AbortSignal(); } abort(r) { const s = this.signal; if (s.aborted) return; s.aborted = true; s.reason = r ?? new DOMException('The operation was aborted.', 'AbortError'); fire(s, new Event('abort')); } }
class TextEncoder { get encoding() { return 'utf-8'; } encode(s = '') { return Uint8Array.from(unescape(encodeURIComponent(s)), (c) => c.charCodeAt(0)); } }
class TextDecoder { get encoding() { return 'utf-8'; } decode(b) { if (!b) return ''; const a = b instanceof Uint8Array ? b : new Uint8Array(b.buffer || b); let s = ''; for (let i = 0; i < a.length; i++) s += String.fromCharCode(a[i]); try { return decodeURIComponent(escape(s)); } catch { return s; } } }

// ---- observers and the rest ----
class MutationObserver { constructor(f) { this.f = f; this.on = []; this.q = []; } observe(node, opt) { if (opt.attributeFilter || opt.attributeOldValue) opt = { ...opt, attributes: true }; this.on.push({ node, opt }); if (!watchers.includes(this)) watchers.push(this); } add(r) { if (!this.q.length) queueMicrotask(() => { const q = this.takeRecords(); if (q.length) try { this.f(q, this); } catch (e) { report(e); } }); this.q.push(r); } takeRecords() { const q = this.q; this.q = []; return q; } disconnect() { this.on = []; this.q = []; const i = watchers.indexOf(this); if (i >= 0) watchers.splice(i, 1); } }
class Seen { constructor(f) { this.f = f; this.s = new Set(); } observe(t) { if (this.s.has(t)) return; this.s.add(t); later(() => { if (this.s.has(t)) this.f([this.entry(t)], this); }, 0); } unobserve(t) { this.s.delete(t); } disconnect() { this.s.clear(); } takeRecords() { return []; } }
class IntersectionObserver extends Seen { entry(t) { const r = t.getBoundingClientRect(); return { target: t, isIntersecting: true, intersectionRatio: 1, boundingClientRect: r, intersectionRect: r, rootBounds: null, time: now() }; } get root() { return null; } get thresholds() { return [0]; } }
class ResizeObserver extends Seen { entry(t) { const r = t.getBoundingClientRect(), b = [{ inlineSize: r.width, blockSize: r.height }]; return { target: t, contentRect: r, borderBoxSize: b, contentBoxSize: b }; } }
const media = (q) => String(q).split(',').some((one) => { let ok = true, neg = /^\s*not\b/.test(one); const [w, h, , dark] = N.view(); if (/\bprint\b/.test(one)) ok = false; for (const [, k, v] of one.matchAll(/\(\s*([\w-]+)\s*(?::\s*([^)]+))?\)/g)) { const px = parseFloat(v) * (/r?em/.test(v || '') ? 16 : 1); ok = ok && ({ 'min-width': w >= px, 'max-width': w <= px, 'min-height': h >= px, 'max-height': h <= px, 'prefers-color-scheme': (v || '').trim() === (dark ? 'dark' : 'light'), orientation: (v || '').trim() === (w >= h ? 'landscape' : 'portrait'), 'prefers-reduced-motion': !/reduce/.test(v || ''), hover: (v || '').trim() !== 'none', pointer: (v || '').trim() === 'fine' }[k] ?? false); } return neg ? !ok : ok; });
const CSS = { escape: (s) => String(s).replace(/[^\w-]|^(\d)/g, (c, d) => d ? `\\3${d} ` : '\\' + c), supports: () => true };
const getComputedStyle = (e) => { const f = { getPropertyValue: (n) => N.style(e._id, n) }; return new Proxy(f, { get: (_, p) => typeof p === 'symbol' ? undefined : p in f ? f[p] : N.style(e._id, kebab(p)), has: () => true }); };
const clone = (v, seen = new Map()) => { if (v === null || typeof v !== 'object') { if (typeof v === 'function') throw new DOMException('could not be cloned', 'DataCloneError'); return v; } if (seen.has(v)) return seen.get(v); let o; if (v instanceof Date) return new Date(v); if (v instanceof RegExp) return new RegExp(v); if (ArrayBuffer.isView(v)) return v.slice(); if (v instanceof Map) { seen.set(v, o = new Map()); v.forEach((x, k) => o.set(clone(k, seen), clone(x, seen))); return o; } if (v instanceof Set) { seen.set(v, o = new Set()); v.forEach((x) => o.add(clone(x, seen))); return o; } seen.set(v, o = Array.isArray(v) ? [] : {}); for (const k of Object.keys(v)) o[k] = clone(v[k], seen); return o; };
const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
const btoa = (s) => { let o = ''; s = String(s); for (let i = 0; i < s.length; i += 3) { const a = s.charCodeAt(i), b = s.charCodeAt(i + 1), c = s.charCodeAt(i + 2); o += B64[a >> 2] + B64[(a & 3) << 4 | (b || 0) >> 4] + (i + 1 < s.length ? B64[(b & 15) << 2 | (c || 0) >> 6] : '=') + (i + 2 < s.length ? B64[c & 63] : '='); } return o; };
const atob = (s) => { let o = '', b = 0, n = 0; for (const c of String(s).replace(/[=\s]/g, '')) { const i = B64.indexOf(c); if (i < 0) throw new DOMException('bad base64', 'InvalidCharacterError'); b = b << 6 | i; n += 6; if (n >= 8) { n -= 8; o += String.fromCharCode(b >> n & 255); } } return o; };
const crypto = { getRandomValues(a) { const v = new Uint8Array(a.buffer, a.byteOffset, a.byteLength); for (let i = 0; i < v.length; i++) v[i] = N.random(); return a; }, randomUUID() { const b = [...this.getRandomValues(new Uint8Array(16))]; b[6] = b[6] & 15 | 64; b[8] = b[8] & 63 | 128; const h = b.map((x) => x.toString(16).padStart(2, '0')).join(''); return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`; } };
const console = {}; for (const l of ['log', 'info', 'debug', 'warn', 'error', 'trace', 'dir', 'table', 'group', 'groupCollapsed']) console[l] = (...a) => log(l === 'warn' || l === 'error' ? l : 'log', a); for (const l of ['groupEnd', 'time', 'timeEnd', 'timeLog', 'count', 'clear', 'profile', 'profileEnd']) console[l] = () => {}; console.assert = (c, ...a) => { if (!c) log('error', ['Assertion failed', ...a]); };
const navigator = { userAgent: 'Mozilla/5.0 (compatible; CaiusBrowser)', appName: 'Netscape', appVersion: '5.0', platform: '', vendor: '', language: 'en-US', languages: ['en-US', 'en'], onLine: true, cookieEnabled: true, hardwareConcurrency: 2, maxTouchPoints: 0, webdriver: false, doNotTrack: '1', clipboard: { writeText: () => Promise.resolve(), readText: () => Promise.reject(new DOMException('denied', 'NotAllowedError')) }, sendBeacon: () => true, vibrate: () => false, mediaDevices: undefined, permissions: { query: () => Promise.resolve({ state: 'denied', addEventListener() {} }) } };
const performance = { now, timeOrigin: Date.now(), mark() { return {}; }, measure() { return { duration: 0 }; }, clearMarks() {}, clearMeasures() {}, getEntriesByType: () => [], getEntriesByName: () => [], timing: { navigationStart: 0 } };

for (const [k, v] of Object.entries({ window: G, self: G, top: G, parent: G, frames: G, document, location, history, navigator, performance, console, customElements, localStorage: store('local'), sessionStorage: store('session'), crypto, CSS, URL, URLSearchParams, Headers, Request, Response, fetch, XMLHttpRequest, FormData, Blob, File: Blob, AbortController, AbortSignal, TextEncoder, TextDecoder, MessageChannel, MessagePort, MutationObserver, IntersectionObserver, ResizeObserver, EventTarget, Node, Element, HTMLElement, SVGElement, SVGSVGElement: SVGElement, CharacterData, Text, Comment, Document, HTMLDocument: Document, DocumentFragment, ShadowRoot: class {}, DOMException, DOMRect, DOMTokenList, NodeList: Array, HTMLCollection: Array, CSSStyleSheet: class { replaceSync() {} insertRule() {} }, NodeFilter: { SHOW_ALL: -1, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_COMMENT: 128, FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3 }, DOMParser: class { parseFromString(h) { const t = document.createElement('div'); t.innerHTML = h; return { body: t, documentElement: t, querySelector: (s) => t.querySelector(s), querySelectorAll: (s) => t.querySelectorAll(s) }; } }, Image: function (w, h) { const i = document.createElement('img'); if (w) i.width = w; if (h) i.height = h; return i; },
  ...kinds, ...ifaces, getComputedStyle, btoa, atob, structuredClone: (v) => clone(v), reportError: report, setTimeout: (f, ms, ...a) => later(f, ms, a), clearTimeout: clear, setInterval: (f, ms, ...a) => later(f, ms, a, true), clearInterval: clear, requestAnimationFrame: (f) => { frames.push({ id: ++ids, f }); return ids; }, cancelAnimationFrame: (id) => { frames = frames.filter((x) => x.id !== id); }, requestIdleCallback: (f) => later(() => f({ didTimeout: false, timeRemaining: () => 10 }), 1), cancelIdleCallback: clear, queueMicrotask: (f) => { Promise.resolve().then(f).catch(report); },
  matchMedia: (q) => ({ matches: media(q), media: q, onchange: null, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => true }), getSelection: () => ({ rangeCount: 0, isCollapsed: true, type: 'None', anchorNode: null, focusNode: null, removeAllRanges() {}, addRange() {}, toString: () => '', getRangeAt: () => null }), scrollTo: (x, y) => { if (typeof x === 'object') { y = x.top; x = x.left; } N.scroll(-1, x ?? G.scrollX, y ?? G.scrollY); }, scrollBy: (x, y) => { if (typeof x === 'object') { y = x.top; x = x.left; } N.scroll(-1, G.scrollX + (x || 0), G.scrollY + (y || 0)); },
  alert: (m) => N.log('dialog', String(m)), confirm: (m) => { N.log('dialog', String(m)); return false; }, prompt: (m) => { N.log('dialog', String(m)); return null; }, open: (u) => { if (u) N.go(new URL(u, location.href).href); return null; }, close() {}, focus() {}, blur() {}, stop() {}, print() {}, postMessage: (d) => later(() => fire(G, new kinds.MessageEvent('message', { data: d, origin: location.origin, source: G })), 0), addEventListener: EventTarget.prototype.addEventListener, removeEventListener: EventTarget.prototype.removeEventListener, dispatchEvent: EventTarget.prototype.dispatchEvent, isSecureContext: true, origin: location.origin, closed: false, name: '', screen: { width: N.view()[0], height: N.view()[1], availWidth: N.view()[0], availHeight: N.view()[1], colorDepth: 24, orientation: { type: 'landscape-primary', angle: 0, addEventListener() {} } } })) Object.defineProperty(G, k, { value: v, writable: true, configurable: true, enumerable: false });
for (const [k, f] of Object.entries({ innerWidth: () => N.view()[0], innerHeight: () => N.view()[1], outerWidth: () => N.view()[0], outerHeight: () => N.view()[1], devicePixelRatio: () => N.view()[2], scrollX: () => N.scrolled(-1)[0], scrollY: () => N.scrolled(-1)[1], pageXOffset: () => N.scrolled(-1)[0], pageYOffset: () => N.scrolled(-1)[1], event: () => undefined })) Object.defineProperty(G, k, { get: f, set() {}, configurable: true });
Object.defineProperty(G, 'location', { get: () => location, set: (v) => { location.href = v; }, configurable: true }); Object.defineProperty(G, 'opener', { value: null, writable: true }); withHandlers(G);

// An element with an id is also a global name, unless something else has that name.
Object.setPrototypeOf(G, new Proxy(Object.getPrototypeOf(G), {
  has: (t, k) => k in t || typeof k === 'string' && N.byid(k) >= 0,
  get: (t, k, r) => k in t ? Reflect.get(t, k, r) : typeof k === 'string' ? wrap(N.byid(k)) ?? undefined : undefined,
}));

// What the engine calls.
return {
  hears: (t) => heard.has(t) || !!document.querySelector(`[on${t}]`),
  fire(id, type, kind, init) { const t = id < 0 ? G : wrap(id); if (!t) return 0; const e = new (kinds[kind] || Event)(type, init || {}); fire(t, e); return (e._s.no ? 1 : 0) | (e._s.stop ? 2 : 0); },
  tick, next,
  running(id) { running = wrap(id); },
  stage(s) { state = s; fire(document, new Event('readystatechange')); if (s === 'interactive') { fire(document, new Event('DOMContentLoaded', { bubbles: true })); } if (s === 'complete') fire(G, new Event('load')); },
  loaded(id, ok) { const n = wrap(id); if (n) fire(n, new Event(ok ? 'load' : 'error')); },
  report,
};
})
