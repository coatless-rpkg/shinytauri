// Behaviour test for the wrapper's link script (inst/tauri/wrapper/src/outside_links.js). Runs from any folder:
//   node --test inst/tauri/wrapper/tests/js/outside-links.test.js
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const SCRIPT = path.join(__dirname, '..', '..', 'src', 'outside_links.js');

// Every setAttribute call on any element, as [element, name, value], and
// every removeAttribute call, as [element, name, null].
let attributeCalls = [];

// A stand-in for a DOM element: a tag, an attribute map and an optional
// parent. It answers only the selector the script may use.
class Element {
  constructor(tag, attributes = {}, parent = null) {
    this.tag = tag;
    this.attributes = new Map(Object.entries(attributes));
    this.parent = parent;
  }

  getAttribute(name) {
    return this.attributes.has(name) ? this.attributes.get(name) : null;
  }

  setAttribute(name, value) {
    attributeCalls.push([this, name, value]);
    this.attributes.set(name, String(value));
  }

  removeAttribute(name) {
    attributeCalls.push([this, name, null]);
    this.attributes.delete(name);
  }

  closest(selector) {
    assert.equal(selector, 'a[href]');
    for (let el = this; el; el = el.parent) {
      if (el.tag === 'a' && el.attributes.has('href')) return el;
    }
    return null;
  }
}

// A stand-in for the main frame's window: its own top.
function mainWindow() {
  const win = {};
  win.top = win;
  return win;
}

// A stand-in for a frame's window whose top page is on `origin`.
function frameUnder(origin) {
  return { top: { location: { origin } } };
}

// Runs the script in a fresh context, as the main frame's or, with
// `options.window`, as a frame's, and returns the context and the recorded
// addEventListener calls.
function load(options = {}) {
  attributeCalls = [];
  const listeners = [];
  const document = {
    baseURI: 'http://127.0.0.1:3838/',
    addEventListener(type, listener, options) {
      listeners.push({ type, listener, options });
    },
  };
  const context = {
    document,
    location: { origin: 'http://127.0.0.1:3838' },
    window: options.window ?? mainWindow(),
    URL,
    Element,
  };
  vm.runInNewContext(fs.readFileSync(SCRIPT, 'utf8'), context);
  return { context, listeners };
}

// The script's click listener, loaded with `options` and called with
// `event`.
function click(event, options = {}) {
  const { listeners } = load(options);
  assert.equal(listeners.length, 1);
  listeners[0].listener(event);
}

function link(href, target) {
  const attributes = { href };
  if (target !== undefined) attributes.target = target;
  return new Element('a', attributes);
}

test('adds one capture-phase click listener and no globals', () => {
  const { context, listeners } = load();
  assert.equal(listeners.length, 1);
  const { type, options } = listeners[0];
  assert.equal(type, 'click');
  // An options object made inside the context has the context's prototype,
  // so compare its members rather than the object.
  const capture = options === true ||
    (typeof options === 'object' && options !== null &&
      options.capture === true && Object.keys(options).length === 1);
  assert.ok(capture, `third argument: ${String(options)}`);
  assert.deepEqual(Object.keys(context).sort(), ['Element', 'URL', 'document', 'location', 'window']);
});

test('outside links get target _blank', () => {
  for (const target of [undefined, '', '_self', '_TOP', '_parent']) {
    const a = link('https://example.org/', target);
    click({ target: a, isTrusted: true });
    assert.equal(a.getAttribute('target'), '_blank', `target ${target}`);
  }
  const a = link('https://example.org/');
  const child = new Element('span', {}, a);
  click({ target: child, isTrusted: true });
  assert.equal(a.getAttribute('target'), '_blank');
});

test('other links are left alone', () => {
  for (const href of ['/x', 'http://127.0.0.1:3838/x', 'mailto:a@b.example', 'http://[']) {
    const a = link(href);
    click({ target: a, isTrusted: true });
    assert.equal(a.getAttribute('target'), null, href);
  }
  const framed = link('https://example.org/', 'frame1');
  click({ target: framed, isTrusted: true });
  assert.equal(framed.getAttribute('target'), 'frame1');
});

test('clicks without a link do nothing', () => {
  const plain = new Element('span', {}, new Element('a', {}, new Element('div')));
  assert.doesNotThrow(() => click({ target: plain, isTrusted: true }));
  assert.deepEqual(attributeCalls, []);
  const { context, listeners } = load();
  assert.doesNotThrow(() => listeners[0].listener({ target: context.document, isTrusted: true }));
  assert.deepEqual(attributeCalls, []);
});

// Each click loads the script afresh, which empties `attributeCalls`, so
// the tests below check it after every click.
test('untrusted clicks change nothing', () => {
  const outside = link('https://example.org/');
  click({ target: outside, isTrusted: false });
  assert.equal(outside.getAttribute('target'), null);
  assert.deepEqual(attributeCalls, []);
  const download = new Element('a', { href: '/report.csv', download: '', target: '_blank' });
  click({ target: download, isTrusted: false });
  assert.equal(download.getAttribute('target'), '_blank');
  assert.deepEqual(attributeCalls, []);
  // A synthetic event made with no isTrusted at all is not trusted either.
  click({ target: outside });
  assert.equal(outside.getAttribute('target'), null);
  assert.deepEqual(attributeCalls, []);
});

test('frames off the top page\'s origin change nothing', () => {
  const unreadable = { top: {} };
  Object.defineProperty(unreadable.top, 'location', {
    get() {
      throw new Error('Blocked a frame from accessing a cross-origin frame');
    },
  });
  for (const window of [frameUnder('https://other.example'), unreadable, { top: null }]) {
    const outside = link('https://example.org/');
    assert.doesNotThrow(() => click({ target: outside, isTrusted: true }, { window }));
    assert.equal(outside.getAttribute('target'), null);
    assert.deepEqual(attributeCalls, []);
    const download = new Element('a', { href: '/report.csv', download: '', target: '_blank' });
    click({ target: download, isTrusted: true }, { window });
    assert.equal(download.getAttribute('target'), '_blank');
    assert.deepEqual(attributeCalls, []);
  }
});

test('same-origin download links lose their target', () => {
  for (const href of [
    'session/0a1b/download/report?w=',
    'http://127.0.0.1:3838/report.csv',
    'blob:http://127.0.0.1:3838/6c8a6f0e-1f7b-4a39-9d0e-6d3f1a1c2b3d',
  ]) {
    for (const download of ['', 'report.csv']) {
      const a = new Element('a', { href, download, target: '_blank' });
      click({ target: a, isTrusted: true });
      assert.equal(a.getAttribute('target'), null, `${href} download=${download}`);
      assert.deepEqual(attributeCalls, [[a, 'target', null]]);
    }
  }
  const framed = new Element('a', { href: '/report.csv', download: '', target: '_blank' });
  click({ target: framed, isTrusted: true }, { window: frameUnder('http://127.0.0.1:3838') });
  assert.equal(framed.getAttribute('target'), null);
  // No target, nothing to remove; a same-origin link with no download
  // attribute keeps its target.
  const plain = new Element('a', { href: '/report.csv', download: '' });
  click({ target: plain, isTrusted: true });
  assert.deepEqual(attributeCalls, []);
  const kept = link('/other', '_blank');
  click({ target: kept, isTrusted: true });
  assert.equal(kept.getAttribute('target'), '_blank');
  assert.deepEqual(attributeCalls, []);
});

test('outside links in a same-origin frame get target _blank', () => {
  const window = frameUnder('http://127.0.0.1:3838');
  for (const target of [undefined, '_self', '_top', '_parent']) {
    const a = link('https://example.org/', target);
    click({ target: a, isTrusted: true }, { window });
    assert.equal(a.getAttribute('target'), '_blank', `target ${target}`);
  }
});
