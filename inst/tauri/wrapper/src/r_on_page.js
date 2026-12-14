// Runs shinylive's R on the page's thread, from macOS 27 on. WebKit there
// gives a worker thread 512 KB of stack and the page 8 MB, and R's evaluator
// needs more than a worker has: a ggplot2 plot ends in "Maximum call stack
// size exceeded". Workers of macOS 15 and 26 have the room.
//
// webR starts R with `new Worker('.../webr-worker.js')`. This gives it an
// object that behaves like that worker and runs the script in a hidden frame
// of the page. Every other worker, Pyodide's too, stays as it is.
//
// It has two costs. While R computes, the page does not react. And a page may
// not wait for a message, so webR has to use its message channel, which
// shinylive chooses when the page is not cross-origin isolated. There R cannot
// wait for the page or be interrupted: `webr::eval_js(await = TRUE)`,
// `readline()` and `browser()` are errors.
(function () {
  'use strict';
  if (window.top !== window || !window.Worker) return;
  var SCRIPT = /\/webr-worker\.js$/;
  var NativeWorker = window.Worker;

  // The bytes of an answer that was read as text with one character for each.
  // WebKit obeys a byte order mark all the same and drops it. UTF-8 text gets
  // both back, unless it is all ASCII, which needs no mark. UTF-16 text comes
  // out as UTF-8.
  function bytesOf(text, frame) {
    if (/[^\0-\x7f\uf780-\uf7ff]/.test(text)) {
      return new frame.Uint8Array(new TextEncoder().encode('\ufeff' + text)).buffer;
    }
    var bytes = new frame.Uint8Array(text.length);
    for (var i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i) & 0xff;
    return bytes.buffer;
  }

  // A page may read a synchronous answer only as text, so this does when it
  // is asked for bytes.
  function requestFor(frame) {
    return class extends frame.XMLHttpRequest {
      open(method, url, async = true, ...rest) {
        this.sync = async === false;
        this.bytes = false;
        this.answer = null;
        super.open(method, url, async, ...rest);
      }
      get responseType() {
        return this.bytes ? 'arraybuffer' : super.responseType;
      }
      set responseType(type) {
        if (!this.sync) {
          super.responseType = type;
        } else if (type === 'arraybuffer') {
          this.bytes = true;
          this.overrideMimeType('text/plain; charset=x-user-defined');
        }
      }
      get response() {
        if (!this.bytes) return super.response;
        if (!this.answer) this.answer = bytesOf(super.responseText, frame);
        return this.answer;
      }
    };
  }

  // The FileReaderSync that only workers have, for the one method R uses. The
  // byte in front keeps WebKit from seeing a byte order mark.
  function readerFor(frame) {
    return class {
      readAsArrayBuffer(blob) {
        var url = URL.createObjectURL(new Blob(['x', blob]));
        try {
          var request = new frame.XMLHttpRequest();
          request.open('GET', url, false);
          request.responseType = 'arraybuffer';
          request.send();
          return request.response.slice(1);
        } finally {
          URL.revokeObjectURL(url);
        }
      }
    };
  }

  class PageWorker extends EventTarget {
    constructor(url) {
      super();
      this.onmessage = null;
      this.onerror = null;
      this.element = document.createElement('iframe');
      this.element.style.display = 'none';
      document.documentElement.appendChild(this.element);
      var frame = this.element.contentWindow;

      // Each channel belongs to the window that receives from it, so that
      // the objects it delivers are that window's own.
      var toPage = new MessageChannel();
      var toR = new frame.MessageChannel();
      this.port = toR.port1;
      toPage.port1.onmessage = (event) => {
        var copy = new MessageEvent('message', { data: event.data });
        if (this.onmessage) this.onmessage(copy);
        this.dispatchEvent(copy);
      };
      frame.postMessage = (data, transfer) => toPage.port2.postMessage(data, transfer);

      frame.console = console;
      frame.addEventListener('error', (event) => console.error(event.error || event.message));
      frame.addEventListener('unhandledrejection', (event) => console.error(event.reason));

      frame.XMLHttpRequest = requestFor(frame);
      frame.FileReaderSync = readerFor(frame);
      // R's loader reads files synchronously only where this exists.
      frame.WorkerGlobalScope = function () {};

      var base = frame.document.createElement('base');
      base.href = url;
      frame.document.head.appendChild(base);
      var script = frame.document.createElement('script');
      script.src = url;
      // What was sent before this waits in the port. A script that stopped on
      // an error listens to nothing.
      script.onload = () => {
        if (typeof frame.onmessage !== 'function') return script.onerror();
        toR.port2.onmessage = (event) => frame.onmessage({ data: event.data });
      };
      script.onerror = () => {
        var failed = new Event('error');
        if (this.onerror) this.onerror(failed);
        this.dispatchEvent(failed);
      };
      frame.document.head.appendChild(script);
    }
    postMessage(data, transfer) {
      this.port.postMessage(data, transfer);
    }
    terminate() {
      this.element.remove();
    }
  }

  window.Worker = new Proxy(NativeWorker, {
    construct(Native, args, target) {
      var url = new URL(args[0], document.baseURI);
      if (url.origin === location.origin && SCRIPT.test(url.pathname)) {
        return new PageWorker(url.href);
      }
      return Reflect.construct(Native, args, target);
    }
  });

  // webR's Worker and its channel must agree, so this goes with the above.
  if (window.crossOriginIsolated) {
    Object.defineProperty(window, 'crossOriginIsolated', { value: false });
  }
})();
