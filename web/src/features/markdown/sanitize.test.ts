import { describe, expect, it } from 'vitest';
import { renderMarkdown } from './render';
import { sanitizeHtml, sanitizeSvg } from './sanitize';

function html(source: string): string {
  return renderMarkdown(source)
    .parts.map((part) => (part.kind === 'html' ? part.html : ''))
    .join('');
}

const ORIGIN = window.location.origin;

function dom(markup: string): HTMLElement {
  const root = document.createElement('div');
  root.innerHTML = markup;
  return root;
}

const IMAGE = `/api/v1/images/${'a'.repeat(64)}.png`;

describe('sanitizeHtml', () => {
  it('drops scripts, frames, forms and styles written as raw HTML', () => {
    const out = html(
      [
        'Hello <script>alert(1)</script>',
        '<iframe src="https://evil.example"></iframe>',
        '<form action="/api/v1/boards"><button formaction="/api/v1/boards">Go</button></form>',
        '<select><option>pick</option></select><textarea>typed</textarea>',
        '<a action="/api/v1/boards" formaction="/api/v1/boards">plain</a>',
        '<style>body { display: none }</style>',
        '<p style="position: fixed">styled</p>',
      ].join('\n\n'),
    );
    expect(out).not.toMatch(
      /<script|<iframe|<form|<button|<select|<option|<textarea|<style|style=|action=/i,
    );
    expect(out).toContain('Hello');
    expect(out).toContain('styled');
  });

  it('removes event handlers from every element', () => {
    const root = dom(
      html('<img src="x" onerror="alert(1)"> <a href="https://a.example" onclick="alert(2)">a</a>'),
    );
    for (const element of Array.from(root.querySelectorAll('*'))) {
      for (const attribute of Array.from(element.attributes)) {
        expect(attribute.name.startsWith('on'), attribute.name).toBe(false);
      }
    }
  });

  it('keeps only web and mail links and judges them where the browser goes', () => {
    const root = dom(
      html(
        [
          '[js](javascript:alert(1))',
          '[js upper](JaVaScRiPt:alert(1))',
          '[data](data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==)',
          '[vb](vbscript:msgbox)',
          '[web](https://example.com/a)',
          '[mail](mailto:a@example.com)',
          '[local](/board?ticket=ARC-0001)',
          '[anchor](#plan)',
          '<a href="javascript:alert(1)">raw</a>',
          '<map><area href="javascript:alert(2)" alt="area"></map>',
        ].join('\n\n'),
      ),
    );
    const href = (text: string) =>
      Array.from(root.querySelectorAll('a'))
        .find((link) => link.textContent === text)
        ?.getAttribute('href') ?? null;
    for (const text of ['js', 'js upper', 'data', 'vb', 'raw']) {
      expect(href(text), text).toBeNull();
    }
    expect(root.querySelector('area')?.hasAttribute('href')).toBe(false);
    expect(href('web')).toBe('https://example.com/a');
    expect(href('mail')).toBe('mailto:a@example.com');
    expect(href('local')).toBe('/board?ticket=ARC-0001');
    expect(href('anchor')).toBe('#plan');
  });

  it('treats paths the browser reads as another host as outside links', () => {
    const root = dom(
      html(
        [
          '<a href="/\\evil.example/a">slash</a>',
          '<a href="/&#9;/evil.example/b">tab</a>',
          '[proto](//evil.example/c)',
          '<map><area href="//evil.example/d" alt="area"></map>',
        ].join('\n\n'),
      ),
    );
    for (const element of Array.from(root.querySelectorAll('a, area'))) {
      const href = element.getAttribute('href') ?? '';
      expect(new URL(href, ORIGIN).host, href).toBe('evil.example');
      expect(href.startsWith('http'), href).toBe(true);
      expect(element.getAttribute('target')).toBe('_blank');
      expect(element.getAttribute('rel')).toBe('noopener noreferrer');
    }
  });

  it('opens outside links in a new tab and drops a target the text sets', () => {
    const root = dom(
      html('[web](https://example.com) [local](/board) <a href="/board" target="_top">raw</a>'),
    );
    const [web, local, raw] = Array.from(root.querySelectorAll('a'));
    expect(web?.getAttribute('target')).toBe('_blank');
    expect(web?.getAttribute('rel')).toBe('noopener noreferrer');
    expect(local?.hasAttribute('target')).toBe(false);
    expect(raw?.hasAttribute('target')).toBe(false);
  });

  it('strips classes, ids and data from raw HTML but keeps the own ones', () => {
    const root = dom(
      html(
        [
          '<div class="db-modal-backdrop" id="main">fake</div>',
          '<p class="step-up-notice" data-foo="1" data-ticket="ARC-0001">notice</p>',
          '<a href="/board?ticket=ARC-0009" data-ticket="ARC-0009" class="md-ticket">spoof</a>',
          '<code class="language-ts">x</code> #ARC-1',
        ].join('\n\n'),
      ),
    );
    expect(root.querySelector('[class="db-modal-backdrop"], [class="step-up-notice"]')).toBeNull();
    expect(root.querySelector('[id]')).toBeNull();
    expect(root.querySelector('[data-foo]')).toBeNull();
    expect(root.querySelector('[data-md]')).toBeNull();
    const tickets = Array.from(root.querySelectorAll('[data-ticket]'));
    expect(tickets.map((link) => link.textContent)).toEqual(['#ARC-1']);
    expect(root.querySelector('a.md-ticket')?.textContent).toBe('#ARC-1');
    expect(root.querySelector('code')?.getAttribute('class')).toBe('language-ts');
  });

  it('drops source sets, pings, dialogs and templates', () => {
    const out = html(
      [
        '<img src="x" srcset="https://tracker.example/a.png 2x">',
        '<a href="https://example.com" ping="https://tracker.example/p">p</a>',
        '<dialog open>fake dialog</dialog>',
        '<template><p>hidden</p></template>',
      ].join('\n\n'),
    );
    expect(out).not.toMatch(/srcset|ping=|<dialog|<template|tracker/i);
  });

  it('drops media and the addresses images do not check', () => {
    const out = html(
      [
        '<video src="https://tracker.example/v.mp4" poster="https://tracker.example/p.png"></video>',
        '<audio src="https://tracker.example/a.mp3"><source src="https://tracker.example/s"><track src="https://tracker.example/t"></audio>',
        '<table background="https://tracker.example/b.png"><tr><td>cell</td></tr></table>',
      ].join('\n\n'),
    );
    expect(out).not.toMatch(/<video|<audio|<source|<track|poster|background|tracker/i);
    expect(out).toContain('cell');
  });

  it('keeps text from reaching or imitating the controls of the app', () => {
    const root = dom(
      html(
        [
          '<label for="save">fake label</label>',
          '<div role="dialog" aria-label="Sign in" aria-modal="true" tabindex="0">fake</div>',
          '<p popover id="x" autofocus>pop</p>',
          '<a href="#x" popovertarget="x" popovertargetaction="show">open</a>',
        ].join('\n\n'),
      ),
    );
    for (const name of [
      'for',
      'role',
      'aria-label',
      'aria-modal',
      'tabindex',
      'popover',
      'autofocus',
      'popovertarget',
      'popovertargetaction',
    ]) {
      expect(root.querySelector(`[${name}]`), name).toBeNull();
    }
    expect(root.textContent).toContain('fake label');
  });

  it('shows pasted images and data images but no foreign or script addresses', () => {
    const root = dom(
      html(
        [
          `![pasted](${IMAGE})`,
          '![data](data:image/png;base64,iVBORw0KGgo=)',
          '![foreign](https://tracker.example/pixel.png)',
          '![svg](data:image/svg+xml;base64,PHN2ZyBvbmxvYWQ9YWxlcnQoMSk+)',
          '![other](/api/v1/boards)',
        ].join('\n\n'),
      ),
    );
    const src = (alt: string) =>
      root.querySelector(`img[alt="${alt}"]`)?.getAttribute('src') ?? null;
    expect(src('pasted')).toBe(IMAGE);
    expect(src('data')).toBe('data:image/png;base64,iVBORw0KGgo=');
    expect(src('foreign')).toBeNull();
    expect(src('svg')).toBeNull();
    expect(src('other')).toBeNull();
  });

  it('removes SVG and MathML written into the text with their payloads', () => {
    const out = html(
      [
        '<svg onload="alert(1)"><script>alert(2)</script><circle r="4"/></svg>',
        '<svg><a href="javascript:alert(3)"><text>x</text></a></svg>',
        '<math><mtext><img src=x onerror=alert(4)></mtext></math>',
      ].join('\n\n'),
    );
    expect(out).not.toMatch(/<svg|<math|onload|onerror|javascript:|<script/i);
  });

  it('turns any other input into a box that cannot change', () => {
    const root = dom(sanitizeHtml('<input type="text" value="x"><input type="checkbox">', 'n'));
    const inputs = Array.from(root.querySelectorAll('input'));
    expect(inputs.map((input) => input.type)).toEqual(['checkbox', 'checkbox']);
    expect(inputs.every((input) => input.disabled)).toBe(true);
  });
});

describe('sanitizeSvg', () => {
  const diagram = (inner: string, attributes = 'viewBox="0 0 120 80"') =>
    `<svg xmlns="http://www.w3.org/2000/svg" ${attributes} width="100%" style="max-width: 120px">${inner}</svg>`;

  it('keeps the drawing, adds the held styles and sizes it from the view box', () => {
    const clean = sanitizeSvg(
      diagram(
        '<style>@import url(https://evil.example/a.css);</style><rect width="10" height="10"/>',
      ),
      ['.node { fill: red }'],
    );
    expect(clean).not.toBeNull();
    expect(clean?.width).toBe(120);
    expect(clean?.height).toBe(80);
    const root = new DOMParser().parseFromString(clean?.xml ?? '', 'image/svg+xml').documentElement;
    expect(root.querySelector('parsererror')).toBeNull();
    expect(root.getAttribute('width')).toBe('120');
    expect(root.hasAttribute('style')).toBe(false);
    const styles = Array.from(root.querySelectorAll('style')).map((style) => style.textContent);
    expect(styles).toEqual(['.node { fill: red }']);
    expect(root.firstElementChild?.localName).toBe('style');
    expect(root.querySelector('rect')).not.toBeNull();
  });

  it('drops scripts, handlers, links, foreign objects and outside references', () => {
    const clean = sanitizeSvg(
      diagram(
        [
          '<script>alert(1)</script>',
          '<g onclick="alert(2)"><rect width="1" height="1" onmouseover="alert(3)"/></g>',
          '<a href="javascript:alert(4)"><text>link</text></a>',
          '<foreignObject><div onclick="alert(5)">html</div></foreignObject>',
          '<image href="https://tracker.example/x.png"/>',
          '<use href="https://evil.example/sprite.svg#a"/>',
          '<animate attributeName="href" to="javascript:alert(6)"/>',
          '<set attributeName="href" to="javascript:alert(8)"/>',
        ].join(''),
        'viewBox="0 0 10 10" onload="alert(7)"',
      ),
    );
    expect(clean?.xml).not.toMatch(
      /script|onclick|onmouseover|onload|javascript:|foreignObject|<image|<use|<animate|<set|tracker/i,
    );
    expect(clean?.xml).toContain('<rect');
  });

  it('gives no image for output that is no SVG', () => {
    expect(sanitizeSvg('<div>no svg</div>')).toBeNull();
    expect(sanitizeSvg('')).toBeNull();
  });

  it('falls back to width and height without a view box', () => {
    const clean = sanitizeSvg(
      '<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200"><rect/></svg>',
    );
    expect([clean?.width, clean?.height]).toEqual([300, 200]);
  });
});
