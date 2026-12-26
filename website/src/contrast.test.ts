import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const src = fileURLToPath(new URL('.', import.meta.url));
const tokens = readFileSync(`${src}next/tokens.css`, 'utf8');

function block(selector: RegExp): Record<string, string> {
  const body = tokens.match(selector)?.[1];
  assert.ok(body, String(selector));
  return Object.fromEntries([...body.matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2].trim()]));
}

const dark = block(/\n:root,\s*\n\.theme-dark \{([\s\S]*?)\n\}/);
const light = { ...dark, ...block(/\n:root\[data-theme="light"\] \{([\s\S]*?)\n\}/) };

type Rgb = number[];
function parse(value: string): [Rgb, number] {
  if (value.startsWith('#')) return [[1, 3, 5].map((i) => parseInt(value.slice(i, i + 2), 16)), 1];
  const [r, g, b, a = 1] = value.match(/[\d.]+/g)!.map(Number);
  return [[r, g, b], a];
}
const over = (top: string, ground: Rgb): Rgb => {
  const [c, a] = parse(top);
  return c.map((v, i) => v * a + ground[i] * (1 - a));
};
const luminance = (c: Rgb) => c
  .map((v) => v / 255)
  .map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
  .reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
const ratio = (a: Rgb, b: Rgb) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

for (const [name, theme] of Object.entries({ dark, light })) {
  test(`${name}: accent text and text on accent fills reach 4.5:1`, () => {
    const text = parse(theme['--accent-strong'])[0];
    for (const ground of ['--canvas-0', '--canvas-1', '--canvas-2', '--canvas-3', '--selected-bg']) {
      const base = parse(theme[ground])[0];
      // Plain, and under the accent washes used for hover, badges and primary buttons.
      for (const wash of [base, over(theme['--glow-2'], base)]) {
        assert.ok(ratio(text, wash) >= 4.5, `${ground}: ${ratio(text, wash).toFixed(2)}`);
      }
    }
    assert.ok(ratio(parse(theme['--accent-contrast'])[0], parse(theme['--accent'])[0]) >= 4.5);
  });
}

test('no stylesheet uses the accent fill colour as text, or page colour on an accent fill', () => {
  const files = (readdirSync(src, { recursive: true }) as string[]).filter((f) => f.endsWith('.css'));
  const bad: string[] = [];
  for (const file of files) {
    const css = readFileSync(`${src}${file}`, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
    for (const [, selector, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      if (selector.includes('__sep')) continue; // decorative separators
      const color = body.match(/(?<![-\w])color:\s*([^;]+)/)?.[1] ?? '';
      const fill = body.match(/(?<![-\w])background(?:-color)?:\s*([^;]+)/)?.[1] ?? '';
      const accentText = /--(accent|electric|chrome-accent)(?![-\w])|--(accent|electric)-dim/.test(color);
      const paleOnAccent = /^var\(--(accent|electric|chrome-accent)[,)]/.test(fill) && /--(bg|canvas-0)\b/.test(color);
      if (accentText || paleOnAccent) bad.push(`${file}: ${selector.trim()}`);
    }
  }
  assert.deepEqual(bad, []);
});
