// Relays the page's console errors and warnings, and its uncaught errors
// and rejections, to the wrapper's log. Tauri adds it to the main
// frame only, on macOS and Linux; Windows reads the same through the
// DevTools protocol. Each message is a JSON string {level, message} posted
// to the wrapper's own handler, which reaches no command. On macOS nothing
// answers it. On Linux wry also hands each post to Tauri's IPC, which
// refuses it and answers in the page (below). The page's console runs
// first, and the relay never throws into the page. No IPC calls, no
// globals.
(function () {
  'use strict';
  try {
    var HANDLER = 'shinytauriConsole';
    // Tauri's Linux answer to each post: a console.error with this text
    // (tauri-2.13.0 src/ipc/protocol.rs:422-429, src/error.rs:50), which a
    // page's own console wrapper may prefix or split. A message holding it
    // is not relayed; relaying it would post again.
    var TAURI_ANSWER = /JSON error: missing field `cmd` at line \d+ column \d+/;
    // The most posts one page load makes: what the wrapper still writes for
    // it, PAGE_CAP lines and the cap's WARN (relay.rs). Whatever the text,
    // this ends a loop the skip above misses. The script runs again at each
    // page load, so the budget starts again as the wrapper's page count does.
    var BUDGET = 101;
    var posted = 0;
    var relaying = false;

    function hasStack(value) {
      return value instanceof Error && typeof value.stack === 'string' && value.stack !== '';
    }

    // An Error with a stack gives its stack. JavaScriptCore's
    // stack holds only the frames, so the error's own line goes first when
    // the stack does not start with it, as V8's does. An error whose own
    // line cannot be read gives the stack alone.
    function text(value) {
      if (!hasStack(value)) return String(value);
      var head;
      try {
        head = String(value);
      } catch (_) {
        return value.stack;
      }
      return value.stack.indexOf(head) === 0 ? value.stack : head + '\n' + value.stack;
    }

    // Posts what `read` gives, unless it gives null, from the top window
    // only, within the budget. A console call made while one is relayed is
    // not relayed.
    function relay(level, read) {
      if (relaying || posted >= BUDGET) return;
      relaying = true;
      try {
        if (window.top !== window) return;
        var message = read();
        if (message === null) return;
        posted += 1;
        window.webkit.messageHandlers[HANDLER].postMessage(
          JSON.stringify({ level: level, message: message }));
      } catch (_) {
        // The page's console has already run; the relay stays silent.
      } finally {
        relaying = false;
      }
    }

    function wrap(name, level) {
      var original = console[name];
      if (typeof original !== 'function') return;
      console[name] = function () {
        var args = arguments;
        var result = original.apply(this, args);
        relay(level, function () {
          var parts = [];
          for (var i = 0; i < args.length; i++) parts.push(text(args[i]));
          var message = parts.join(' ');
          return TAURI_ANSWER.test(message) ? null : message;
        });
        return result;
      };
    }

    wrap('error', 'error');
    wrap('warn', 'warn');

    window.addEventListener('error', function (event) {
      relay('exception', function () {
        return hasStack(event.error) ? text(event.error) : String(event.message);
      });
    });
    window.addEventListener('unhandledrejection', function (event) {
      relay('rejection', function () {
        return text(event.reason);
      });
    });
  } catch (_) {
    // A page without the console or the window this expects keeps going.
  }
})();
