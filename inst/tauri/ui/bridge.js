// Lets the shell's own pages talk to the wrapper. Loaded by a script tag in
// the shell pages only; the app's page never gets it. Same window.lifecycle
// and window.usage APIs as shinyelectron's preload.js; the wrapper answers
// each only in its own window.
(function () {
  'use strict';
  var internals = window.__TAURI_INTERNALS__;
  if (!internals || typeof internals.invoke !== 'function') return;

  // A failed call goes to the page console as a warning, which the console
  // relay writes to the log. `not allowed` is the wrapper's sender
  // check, which has already written its WARN; the shell page's last poll
  // meets it at every move to the app page, so it goes as info, which the
  // relay leaves out.
  function report(what, e) {
    var line = '[bridge] ' + what + ': ' + e;
    if (e === 'not allowed') console.info(line); else console.warn(line);
  }

  function act(action) {
    internals.invoke('lifecycle_action', { action: action })
      .catch(function (e) { report(action.type, e); });
  }

  // Ask for each batch in turn; the wrapper answers as soon as there is something new.
  function follow(command, deliver) {
    var after = null;
    (function next() {
      internals.invoke(command, { after: after }).then(function (batch) {
        after = batch.seq;
        batch.items.forEach(function (item) {
          try { deliver(item); } catch (e) { console.error(e); }
        });
        next();
      }, function (e) {
        report(command, e);
        setTimeout(next, 1000);
      });
    })();
  }

  window.lifecycle = Object.freeze({
    onStatus: function (cb) { follow('lifecycle_next', cb); },
    retry: function () { act({ type: 'retry' }); },
    quit: function () { act({ type: 'quit' }); },
    install: function (data) { act(Object.assign({}, data, { type: 'install' })); },
    skipInstall: function () { act({ type: 'skip_install' }); },
    selectRuntime: function (data) { act(Object.assign({}, data, { type: 'select_runtime' })); },
    selectApp: function (appId) { act({ type: 'select_app', appId: appId }); },
    backToLauncher: function () { act({ type: 'back_to_launcher' }); }
  });

  window.usage = Object.freeze({
    onReading: function (cb) { follow('usage_next', cb); }
  });
})();
