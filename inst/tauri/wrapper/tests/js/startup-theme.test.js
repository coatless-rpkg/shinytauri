// Behaviour test for the startup page's head script (inst/tauri/ui/lifecycle.html), which gives a suite app's startup screen
// that app's colours. Runs from any folder:
//   node --test inst/tauri/wrapper/tests/js/startup-theme.test.js
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const PAGE = path.join(__dirname, '..', '..', '..', 'ui', 'lifecycle.html');

// The body of the first <script> before </head> in the page template.
function headScript() {
  const html = fs.readFileSync(PAGE, 'utf8');
  const end = html.indexOf('</head>');
  assert.ok(end >= 0, 'no </head> in lifecycle.html');
  const match = /<script\b[^>]*>([\s\S]*?)<\/script>/i.exec(html.slice(0, end));
  assert.ok(match, 'no <script> before </head> in lifecycle.html');
  return match[1];
}

// Runs the head script for a page address whose query is `search`, with
// `themes` in place of the app themes the export writes. Returns the
// setProperty calls, as [name, value].
function run(search, themes) {
  const calls = [];
  const code = headScript().replace('{{{app_themes_json}}}', JSON.stringify(themes));
  const context = {
    location: { search },
    URLSearchParams,
    document: {
      documentElement: {
        style: {
          setProperty(name, value) {
            calls.push([name, value]);
          },
        },
      },
    },
  };
  vm.runInNewContext(code, context);
  return calls;
}

// One app with its own brand and one without.
const THEMES = {
  alpha: {
    background: '#1a1a2e',
    foreground: '#eeeeee',
    primary: '#e94560',
    on_primary: '#ffffff',
    border_strong: '#444444',
  },
};

test('the app named in ?app= gets its theme, in order', () => {
  assert.deepEqual(run('?app=alpha', THEMES), [
    ['--se-background', '#1a1a2e'],
    ['--se-foreground', '#eeeeee'],
    ['--se-primary', '#e94560'],
    ['--se-on-primary', '#ffffff'],
    ['--se-border-strong', '#444444'],
  ]);
});

test('no theme for the app means no colours set', () => {
  for (const search of ['', '?app=beta', '?app=__proto__', '?app=constructor', '?app=hasOwnProperty', '?app=']) {
    assert.deepEqual(run(search, THEMES), [], `search ${JSON.stringify(search)}`);
  }
  assert.deepEqual(run('?app=alpha', {}), []);
});
