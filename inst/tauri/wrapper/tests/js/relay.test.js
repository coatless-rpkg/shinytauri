// Behaviour test for the wrapper's console relay script (inst/tauri/wrapper/src/relay.js). Runs from any folder:
//   node --test inst/tauri/wrapper/tests/js/relay.test.js
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const SCRIPT = path.join(__dirname, '..', '..', 'src', 'relay.js');
const BRIDGE = path.join(__dirname, '..', '..', '..', 'ui', 'bridge.js');

// What Tauri's IPC answers on Linux to a message it cannot read
// (tauri-2.13.0 src/ipc/protocol.rs:422-429), here for the relay's own
// message `{"level":"error","message":"boom"}`.
const TAURI_ANSWER = 'JSON error: missing field `cmd` at line 1 column 34';

// Runs the script in a fresh context. `events` records, in order, each
// call of the page's own console functions (`original <name>`) and each
// post (`post`); `calls` holds each original call's `this` and arguments,
// `posts` each posted body, and `listeners` each addEventListener call.
// `top` false puts the script in a frame; `webkit` false takes
// window.webkit away; `postMessage` replaces the handler's.
function load({ top = true, webkit = true, postMessage, consoleObject } = {}) {
  const events = [];
  const calls = [];
  const posts = [];
  const listeners = [];
  const original = (name) => function (...args) {
    events.push(`original ${name}`);
    calls.push({ name, self: this, args });
  };
  const console = consoleObject !== undefined ? consoleObject : {
    error: original('error'),
    warn: original('warn'),
    log: original('log'),
    info: original('info'),
  };
  const window = {
    addEventListener(type, listener, options) {
      listeners.push({ type, listener, options });
    },
  };
  window.top = top ? window : {};
  if (webkit) {
    window.webkit = {
      messageHandlers: {
        shinytauriConsole: {
          postMessage: postMessage || function (body) {
            events.push('post');
            posts.push(body);
          },
        },
      },
    };
  }
  const context = vm.createContext({ window, console });
  vm.runInContext(fs.readFileSync(SCRIPT, 'utf8'), context);
  return { context, console, events, calls, posts, listeners };
}

// The one listener of `type`.
function listener(listeners, type) {
  const found = listeners.filter((l) => l.type === type);
  assert.equal(found.length, 1, type);
  return found[0].listener;
}

test('console.error and console.warn reach the page console first, then post', () => {
  const page = load();
  const arg = { toString() { return 'thing'; } };
  page.console.error('a', 1, arg);
  page.console.warn('careful');

  assert.deepEqual(page.events, ['original error', 'post', 'original warn', 'post']);
  assert.equal(page.calls[0].self, page.console);
  assert.equal(page.calls[0].args.length, 3);
  assert.equal(page.calls[0].args[0], 'a');
  assert.equal(page.calls[0].args[1], 1);
  assert.equal(page.calls[0].args[2], arg);
  assert.deepEqual(page.posts, [
    '{"level":"error","message":"a 1 thing"}',
    '{"level":"warn","message":"careful"}',
  ]);
});

test('console.log and console.info are neither wrapped nor posted', () => {
  const page = load();
  const { log, info } = page.console;
  page.console.log('a');
  page.console.info('b');
  // The functions are still the page's own.
  assert.equal(page.console.log, log);
  assert.equal(page.console.info, info);
  assert.deepEqual(page.events, ['original log', 'original info']);
  assert.deepEqual(page.posts, []);
});

test('only the top window posts', () => {
  const page = load({ top: false });
  page.console.error('x');
  assert.deepEqual(page.events, ['original error']);
  assert.deepEqual(page.posts, []);
});

test('with no window.webkit the page console still works and nothing throws', () => {
  const page = load({ webkit: false });
  assert.doesNotThrow(() => page.console.error('x'));
  assert.deepEqual(page.events, ['original error']);
});

test('a post that throws, or an argument that cannot be read, throws nothing', () => {
  const failing = load({ postMessage() { throw new Error('no'); } });
  assert.doesNotThrow(() => failing.console.error('x'));
  assert.deepEqual(failing.events, ['original error']);

  const page = load();
  const unreadable = { toString() { throw new Error('no'); } };
  assert.doesNotThrow(() => page.console.error('x', unreadable));
  assert.deepEqual(page.events, ['original error']);
  assert.equal(page.calls[0].args[1], unreadable);
  // A value with no toString at all.
  assert.doesNotThrow(() => page.console.warn(Object.create(null)));
  assert.deepEqual(page.posts, []);
});

test('a console call made while one is relayed is not relayed again', () => {
  const page = load();
  const noisy = { toString() { page.console.error('inner'); return 'outer'; } };
  page.console.error(noisy);
  assert.deepEqual(page.events, ['original error', 'original error', 'post']);
  assert.deepEqual(page.posts, ['{"level":"error","message":"outer"}']);
});

test("Tauri's answer to a relayed message is not relayed, whatever surrounds it", () => {
  const page = load();
  page.console.error(TAURI_ANSWER);
  page.console.error('JSON error: missing field `cmd` at line 1 column 9');
  page.console.warn(TAURI_ANSWER);
  page.console.error('[app]', TAURI_ANSWER, 'x');
  page.console.error('12:00:01 ' + TAURI_ANSWER);
  assert.deepEqual(page.events, [
    'original error', 'original error', 'original warn', 'original error', 'original error',
  ]);
  assert.deepEqual(page.posts, []);
  // A page message without that text is still posted.
  page.console.error('JSON error: something else');
  assert.deepEqual(page.posts, ['{"level":"error","message":"JSON error: something else"}']);
});

// On Linux each post also reaches Tauri's IPC, which answers it later with
// `console.error(<TAURI_ANSWER>)` evaluated in the page. Here each post
// queues that answer, and `drain` delivers the queued answers in turn
// through whatever console.error the page has then, until none is left or
// `rounds` have passed.
function tauriEcho(page) {
  const queued = [];
  const answer = (text) => queued.push(text);
  const drain = (rounds) => {
    let n = 0;
    while (queued.length > 0 && n < rounds) {
      page.console.error(queued.shift());
      n += 1;
    }
    return n;
  };
  return { answer, drain, queued };
}

test("a page's own console wrapper that adds a prefix does not loop with Tauri's answer", () => {
  let echo;
  const page = load({
    postMessage(body) {
      page.posts.push(body);
      echo.answer(TAURI_ANSWER);
    },
  });
  echo = tauriEcho(page);
  // The page wraps console.error after the relay script, as a page may.
  const relayed = page.console.error;
  page.console.error = function (...args) {
    return relayed.apply(this, ['[app]', ...args]);
  };

  page.console.error('boom');
  const rounds = echo.drain(1000);
  assert.equal(rounds, 1, "Tauri's one answer, and no answer to it");
  assert.deepEqual(page.posts, ['{"level":"error","message":"[app] boom"}']);
  assert.equal(echo.queued.length, 0);
});

test('one page load posts at most 101 messages, whatever their text', () => {
  // A page wrapper that hides Tauri's answer from the skip, by spelling it
  // backwards: only the budget can end this loop.
  let echo;
  const page = load({
    postMessage(body) {
      page.posts.push(body);
      echo.answer(TAURI_ANSWER);
    },
  });
  echo = tauriEcho(page);
  const relayed = page.console.error;
  page.console.error = function (...args) {
    return relayed.apply(this, args.map((a) => String(a).split('').reverse().join('')));
  };
  page.console.error('boom');
  echo.drain(10000);
  assert.equal(page.posts.length, 101);
  assert.equal(echo.queued.length, 0, 'the loop ended');

  // Uncaught errors and rejections count too, and the page's console
  // still runs once the budget is used up.
  const full = load();
  for (let i = 0; i < 100; i++) full.console.warn('w' + i);
  listener(full.listeners, 'unhandledrejection')({ reason: 'r' });
  listener(full.listeners, 'error')({ error: null, message: 'e' });
  full.console.error('late');
  assert.equal(full.posts.length, 101);
  assert.equal(JSON.parse(full.posts[100]).message, 'r');
  assert.equal(full.events.filter((e) => e === 'original error').length, 1);

  // The next page load runs the script again, with a budget of its own.
  const next = load();
  next.console.error('first of the next page');
  assert.equal(next.posts.length, 1);
});

test("a shell page's poll refused by the sender check stays out of the log", async () => {
  // bridge.js runs in the shell pages beside the relay. At the move to the
  // app, its last lifecycle_next is refused with `not allowed`, which the
  // wrapper already writes as a WARN; the page console keeps it as info.
  const page = load();
  const answers = { lifecycle_next: 'not allowed', lifecycle_action: 'not allowed' };
  page.context.window.__TAURI_INTERNALS__ = {
    invoke: (command) => Promise.reject(answers[command]),
  };
  page.context.setTimeout = () => {};
  vm.runInContext(fs.readFileSync(BRIDGE, 'utf8'), page.context);
  page.context.window.lifecycle.onStatus(() => {});
  page.context.window.lifecycle.retry();
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(page.events, ['original info', 'original info']);
  assert.deepEqual(page.calls.map((c) => c.args.join(' ')).sort(), [
    '[bridge] lifecycle_next: not allowed',
    '[bridge] retry: not allowed',
  ]);
  assert.deepEqual(page.posts, []);

  // Any other failure is still a warning, and relayed.
  answers.lifecycle_action = 'boom';
  page.context.window.lifecycle.quit();
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(page.posts, ['{"level":"warn","message":"[bridge] quit: boom"}']);
});

test('an Error gives its stack, led by its own line when the stack lacks it', () => {
  const page = load();
  const jsc = vm.runInContext('var e = new Error("boom"); e.stack = "f@x.js:1:2"; e', page.context);
  const v8 = vm.runInContext('var e = new TypeError("bad"); e.stack = "TypeError: bad\\n    at f (x.js:1:2)"; e', page.context);
  const bare = vm.runInContext('var e = new Error("plain"); e.stack = ""; e', page.context);
  page.console.error(jsc);
  page.console.error(v8);
  page.console.error(bare);
  assert.deepEqual(page.posts.map((body) => JSON.parse(body).message), [
    'Error: boom\nf@x.js:1:2',
    'TypeError: bad\n    at f (x.js:1:2)',
    'Error: plain',
  ]);
});

test("an Error whose own line cannot be read still gives its stack", () => {
  const page = load();
  // The literal rule gives the stack here; the lead line is only ever added to
  // it.
  const unreadable = vm.runInContext(
    'class Bad extends Error { toString() { throw new Error("no"); } }' +
    'var e = new Bad("bad"); e.stack = "g@x.js:3:4"; e', page.context);
  page.console.error('lead', unreadable);
  listener(page.listeners, 'error')({ error: unreadable, message: 'Bad: bad' });
  listener(page.listeners, 'unhandledrejection')({ reason: unreadable });
  assert.deepEqual(page.posts.map((body) => JSON.parse(body)), [
    { level: 'error', message: 'lead g@x.js:3:4' },
    { level: 'exception', message: 'g@x.js:3:4' },
    { level: 'rejection', message: 'g@x.js:3:4' },
  ]);
});

test('uncaught errors and rejections are posted', () => {
  const page = load();
  const error = vm.runInContext('var e = new Error("boom"); e.stack = "f@x.js:1:2"; e', page.context);
  const onError = listener(page.listeners, 'error');
  const onRejection = listener(page.listeners, 'unhandledrejection');

  onError({ error, message: 'Error: boom' });
  onError({ error: 'thrown text', message: 'Uncaught thrown text' });
  onError({ error: null, message: 'Script error.' });
  onRejection({ reason: error });
  onRejection({ reason: 'nope' });
  onRejection({ reason: { toString() { throw new Error('no'); } } });

  assert.deepEqual(page.posts.map((body) => JSON.parse(body)), [
    { level: 'exception', message: 'Error: boom\nf@x.js:1:2' },
    { level: 'exception', message: 'Uncaught thrown text' },
    { level: 'exception', message: 'Script error.' },
    { level: 'rejection', message: 'Error: boom\nf@x.js:1:2' },
    { level: 'rejection', message: 'nope' },
  ]);
  // Bubbling listeners, so resource load errors are not heard.
  for (const l of page.listeners) assert.ok(!l.options, `${l.type}: ${String(l.options)}`);
});

test('a page with no console or no addEventListener loads it without a throw', () => {
  assert.doesNotThrow(() => load({ consoleObject: null }));
  const context = vm.createContext({ window: {}, console: {} });
  assert.doesNotThrow(() => vm.runInContext(fs.readFileSync(SCRIPT, 'utf8'), context));
});

test('the script adds no globals', () => {
  const page = load();
  assert.deepEqual(Object.keys(page.context).sort(), ['console', 'window']);
});
