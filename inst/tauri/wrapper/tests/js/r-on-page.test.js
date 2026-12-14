// Behaviour test for the script that runs shinylive's R on the page's thread (inst/tauri/wrapper/src/r_on_page.js). Runs from any folder:
//   node --test inst/tauri/wrapper/tests/js/r-on-page.test.js
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const SCRIPT = path.join(__dirname, '..', '..', 'src', 'r_on_page.js');
const PAGE = 'http://127.0.0.1:4100/a/';

// A stand-in for the browser's request: it answers as WebKit does once the
// type that asks for one character per byte is set, and refuses what a page
// refuses. WebKit obeys a byte order mark before that type.
class Request {
  open(method, url, async) {
    this.opened = [method, url, async];
    this.kind = '';
  }
  get responseType() { return this.kind; }
  set responseType(type) {
    if (this.opened[2] === false) throw new Error('InvalidAccessError');
    this.kind = type;
  }
  overrideMimeType(type) { this.mime = type; }
  send() {}
  // The bytes of the address, such as `bytes:41ff`, or of a Blob.
  get responseText() {
    if (!this.mime) return 'text';
    const bytes = sent.get(this.opened[1]) || Buffer.from(this.opened[1].split(':')[1], 'hex');
    for (const [mark, name] of [['efbbbf', 'utf-8'], ['fffe', 'utf-16le'], ['feff', 'utf-16be']]) {
      if (bytes.toString('hex').startsWith(mark)) return new TextDecoder(name).decode(bytes);
    }
    return Array.from(bytes, (b) => String.fromCharCode(b < 0x80 ? b : 0xf700 + b)).join('');
  }
  get response() { return this.responseText; }
}

// Blobs whose bytes can be read at once, and their addresses.
class Blob {
  constructor(parts) {
    this.bytes = Buffer.concat(parts.map((part) => part.bytes || Buffer.from(part)));
  }
}
const sent = new Map();
class Address extends URL {
  static createObjectURL(blob) {
    const url = `blob:${PAGE}${sent.size}`;
    sent.set(url, blob.bytes);
    return url;
  }
  static revokeObjectURL(url) { sent.delete(url); }
}

// An open channel would keep Node running, so each test ends by closing its.
const channels = [];
function Channel() {
  const channel = new MessageChannel();
  channels.push(channel);
  return channel;
}
test.afterEach(() => channels.splice(0).forEach((channel) => channel.port1.close()));

// The page the script runs in, and the hidden frames it adds.
function page(options = {}) {
  const frames = [];
  function element(tag) {
    const made = { tag, style: {}, removed: false, remove() { this.removed = true; } };
    if (tag === 'iframe') {
      const added = [];
      made.contentWindow = {
        MessageChannel: Channel,
        XMLHttpRequest: Request,
        Uint8Array: class extends Uint8Array {},
        added,
        addEventListener() {},
        document: { createElement: element, head: { appendChild: (child) => added.push(child) } }
      };
      frames.push(made);
    }
    return made;
  }
  const logged = [];
  const window = {
    URL: Address, Blob, TextEncoder, EventTarget, Event, MessageEvent, MessageChannel: Channel,
    Reflect, Proxy,
    location: new URL(PAGE),
    document: { baseURI: PAGE, createElement: element, documentElement: { appendChild() {} } },
    console: { error: (...args) => logged.push(args) },
    Worker: class { constructor(url) { this.native = String(url); } },
    crossOriginIsolated: options.isolated !== false
  };
  window.window = window;
  window.top = options.framed ? {} : window;
  vm.runInNewContext(fs.readFileSync(SCRIPT, 'utf8'), window, { filename: SCRIPT });
  return { window, frames, logged };
}

const hex = (buffer) => Buffer.from(buffer).toString('hex');

// Resolves with the next message that `worker` gives.
const answer = (worker) => new Promise((resolve) => { worker.onmessage = (e) => resolve(e.data); });

// A worker that runs on the page, and its frame.
function started(url) {
  const { window, frames, logged } = page();
  const worker = new window.Worker(url);
  const frame = frames[0].contentWindow;
  return { worker, element: frames[0], frame, logged };
}

test('only webR\'s worker runs on the page', () => {
  const { window, frames } = page();
  for (const url of ['shinylive/pyodide-worker.js', 'blob:http://127.0.0.1:4100/x',
    'https://example.org/webr/webr-worker.js', 'my-webr-worker.js.txt']) {
    assert.equal(new window.Worker(url).native, url);
  }
  assert.equal(frames.length, 0);
  const worker = new window.Worker('shinylive/webr/webr-worker.js');
  assert.equal(worker.native, undefined);
  assert.equal(frames.length, 1);
  const [base, script] = frames[0].contentWindow.added;
  assert.equal(base.href, PAGE + 'shinylive/webr/webr-worker.js');
  assert.equal(script.src, PAGE + 'shinylive/webr/webr-worker.js');
  assert.equal(frames[0].style.display, 'none');
});

test('messages go both ways, and those sent early wait', async () => {
  const { worker, frame } = started('webr-worker.js');
  const heard = [];
  worker.postMessage({ n: 1 });
  const second = new Promise((resolve) => {
    frame.onmessage = (event) => {
      heard.push(event.data.n);
      if (heard.length === 2) resolve();
    };
  });
  frame.added[1].onload();
  worker.postMessage({ n: 2 });
  await second;
  assert.deepEqual(heard, [1, 2]);

  const reply = answer(worker);
  let listened = null;
  worker.addEventListener('message', (event) => { listened = event.data; });
  frame.postMessage({ type: 'resolve' });
  assert.deepEqual(await reply, { type: 'resolve' });
  assert.deepEqual(listened, { type: 'resolve' });
});

test('a synchronous request for bytes gives bytes, and the others are left alone', () => {
  const { worker, frame } = started('webr-worker.js');
  const sync = new frame.XMLHttpRequest();
  sync.open('GET', 'bytes:41ff0080', false);
  sync.responseType = 'arraybuffer';
  assert.equal(sync.responseType, 'arraybuffer');
  assert.equal(hex(sync.response), '41ff0080');
  assert.equal(sync.response, sync.response);

  const text = new frame.XMLHttpRequest();
  text.open('GET', 'a.txt', false);
  assert.equal(text.response, 'text');
  const later = new frame.XMLHttpRequest();
  later.open('GET', 'a.bin');
  later.responseType = 'arraybuffer';
  assert.deepEqual([later.responseType, later.mime], ['arraybuffer', undefined]);
});

test('text that begins with a byte order mark keeps its bytes', () => {
  const { frame } = started('webr-worker.js');
  const read = (bytes) => {
    const request = new frame.XMLHttpRequest();
    request.open('GET', `bytes:${bytes}`, false);
    request.responseType = 'arraybuffer';
    return hex(request.response);
  };
  const excel = Buffer.from('\ufeffcaf\u00e9,5 \u20ac\r\n').toString('hex');
  assert.equal(read(excel), excel);
  // The check mark that a style sheet has as a character of its own.
  const icon = Buffer.from('\ufeffcontent:"\uf00c"').toString('hex');
  assert.equal(read(icon), icon);
  // WebKit hands over the same text as without the mark.
  assert.equal(read('efbbbf612c62'), '612c62');
});

test('a part of a file keeps its bytes, whatever it begins with', () => {
  const { frame } = started('webr-worker.js');
  const reader = new frame.FileReaderSync();
  for (const bytes of ['fffe10203040', 'feff00d8', 'efbbbfc3a9ff', '0041ff', '']) {
    const part = new Blob([Buffer.from(bytes, 'hex')]);
    assert.equal(hex(reader.readAsArrayBuffer(part)), bytes);
  }
  assert.equal(sent.size, 0);
});

test('a class of an app that extends Worker keeps its methods', () => {
  const { window } = page();
  class Pool extends window.Worker {
    run() { return 'ran'; }
  }
  const pool = new Pool('pool.js');
  assert.equal(pool.run(), 'ran');
  assert.ok(pool instanceof window.Worker);
});

test('what a message hands over arrives, both ways', async () => {
  const { worker, frame } = started('webr-worker.js');
  const [out, back] = [new Channel(), new Channel()];
  const heard = new Promise((resolve) => { frame.onmessage = (event) => resolve(event.data); });
  frame.added[1].onload();
  worker.postMessage({ port: out.port1 }, [out.port1]);
  assert.equal(typeof (await heard).port.postMessage, 'function');
  const reply = answer(worker);
  frame.postMessage({ port: back.port1 }, [back.port1]);
  assert.equal(typeof (await reply).port.postMessage, 'function');
});

test('a script that stops while it loads is an error of the worker', () => {
  const { worker, frame } = started('webr-worker.js');
  let failed = 0;
  worker.onerror = () => { failed += 1; };
  frame.added[1].onload();
  assert.equal(failed, 1);
});

test('a script that does not load is an error of the worker, and terminate removes the frame', () => {
  const { worker, element, frame } = started('webr-worker.js');
  let failed = 0;
  worker.onerror = () => { failed += 1; };
  frame.added[1].onerror();
  assert.equal(failed, 1);
  worker.terminate();
  assert.equal(element.removed, true);
});

test('webR is told to use its message channel', () => {
  assert.equal(page().window.crossOriginIsolated, false);
  assert.equal(page({ isolated: false }).window.crossOriginIsolated, false);
});

test('a frame keeps its own worker', () => {
  const { window } = page({ framed: true });
  assert.equal(new window.Worker('webr-worker.js').native, 'webr-worker.js');
  assert.equal(window.crossOriginIsolated, true);
});
