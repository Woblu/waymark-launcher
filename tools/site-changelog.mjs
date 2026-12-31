// Copies CHANGELOG.md into the site's changelog page, between its two markers.
// Run it from anywhere after editing the changelog: node tools/site-changelog.mjs
import { readFileSync, writeFileSync } from 'node:fs';

const root = new URL('..', import.meta.url);
const page = new URL('apps/site/changelog.html', root);
const START = '<!-- releases -->';
const END = '<!-- end of releases -->';

const escape = (text) => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
const inline = (text) =>
  escape(text)
    .replace(/`([^`]+)`/g, '<code>$1</code>')
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    .replace(/\[([^\]]+)\]\((https:[^)\s]+)\)/g, '<a href="$2">$1</a>');

const out = [];
let open = null;
const close = () => {
  if (open) out.push(`        </${open}>`);
  open = null;
};

const lines = readFileSync(new URL('CHANGELOG.md', root), 'utf8').split(/\r?\n/);
let started = false;
for (const line of lines) {
  const release = line.match(/^## (\S+)(?: \((.+)\))?$/);
  if (release) {
    close();
    // What isn't released yet has no place on the site.
    const before = started;
    started = release[1] !== 'Unreleased';
    if (before) out.push('      </section>', '');
    if (!started) continue;
    const [, version, date] = release;
    out.push(`      <section class="release" id="v${version}">`, `        <h2>${version}${date ? ` <span>${escape(date)}</span>` : ''}</h2>`);
  } else if (!started || !line.trim()) {
    continue;
  } else if (line.startsWith('### ')) {
    close();
    out.push(`        <h3>${inline(line.slice(4))}</h3>`);
  } else if (line.startsWith('- ')) {
    if (!open) out.push(`        <${(open = 'ul')}>`);
    out.push(`          <li>${inline(line.slice(2))}</li>`);
  } else if (/^\S/.test(line)) {
    close();
    out.push(`        <p>${inline(line)}</p>`);
  } else {
    throw new Error(`Don't know what to do with this line: ${line}`);
  }
}
close();
if (started) out.push('      </section>');

const html = readFileSync(page, 'utf8');
const from = html.indexOf(START);
const to = html.indexOf(END);
if (from < 0 || to < from) throw new Error('The changelog page has lost its markers');
writeFileSync(page, `${html.slice(0, from + START.length)}\n${out.join('\n')}\n      ${html.slice(to)}`);
console.log(`${out.filter((line) => line.includes('class="release"')).length} releases written`);
