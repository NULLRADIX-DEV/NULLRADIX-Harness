import { QueryClientProvider } from '@tanstack/react-query';
import { render, screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createQueryClient } from '../../app/queryClient';
import { fakeApi } from '../../test/fakeApi';
import { ThemeProvider } from '../../shared/ui/ThemeProvider';
import { MermaidBlock } from './MermaidBlock';

const seen = vi.hoisted(() => ({ styleInPage: true, inlineStyle: '' }));

vi.mock('mermaid', () => ({
  default: {
    initialize: vi.fn(),
    // draws like Mermaid does: inline styles and a style block inside the page
    render: vi.fn((id: string, source: string, box: HTMLElement) => {
      if (source.includes('broken')) return Promise.reject(new Error('Parse error on line 1'));
      const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
      svg.setAttribute('id', id);
      svg.setAttribute('viewBox', '0 0 200 100');
      const style = document.createElement('style');
      style.textContent = '.node { fill: red }';
      svg.insertBefore(style, null);
      const rect = document.createElementNS('http://www.w3.org/2000/svg', 'rect');
      rect.setAttribute('style', 'fill: blue');
      svg.appendChild(rect);
      box.appendChild(svg);
      seen.styleInPage = style.isConnected;
      seen.inlineStyle = rect.style.fill;
      return Promise.resolve({
        svg: box.innerHTML.replace('</svg>', '<script>alert(1)</script></svg>'),
      });
    }),
  },
}));

function show(source: string) {
  fakeApi();
  render(
    <QueryClientProvider client={createQueryClient({ retry: false })}>
      <ThemeProvider>
        <MermaidBlock source={source} title="ARC-0001 Diagram" />
      </ThemeProvider>
    </QueryClientProvider>,
  );
}

function svgOf(image: HTMLElement): string {
  const src = image.getAttribute('src') ?? '';
  return decodeURIComponent(src.replace('data:image/svg+xml;charset=utf-8,', ''));
}

describe('MermaidBlock', () => {
  beforeEach(() => {
    seen.styleInPage = true;
    seen.inlineStyle = '';
  });

  it('draws the diagram as a sanitized image without inline styles in the page', async () => {
    const before = Object.getOwnPropertyDescriptor(Element.prototype, 'setAttribute');
    show('graph TD; A-->B');
    const image = await screen.findByRole('img', { name: 'ARC-0001 Diagram' });
    expect(image).toHaveAttribute('width', '200');
    const svg = svgOf(image);
    expect(svg).toContain('<rect');
    expect(svg).toContain('.node { fill: red }');
    expect(svg).not.toMatch(/script/);
    // the style block never reached the page and the inline style went through CSSOM
    expect(seen.styleInPage).toBe(false);
    expect(seen.inlineStyle).toBe('blue');
    expect(Object.getOwnPropertyDescriptor(Element.prototype, 'setAttribute')).toEqual(before);
    expect(document.querySelector('.md-measure')).toBeNull();
  });

  it('opens full size and zooms with the keys', async () => {
    show('graph TD; A-->B');
    await userEvent.click(
      await screen.findByRole('button', { name: 'Open ARC-0001 Diagram full size' }),
    );
    const dialog = await screen.findByRole('dialog', { name: 'ARC-0001 Diagram' });
    expect(dialog).toBeInTheDocument();
    const stage = screen.getByRole('group', { name: /Diagram, \+ and - zoom/ });
    stage.focus();
    const zoom = () => screen.getByText(/ %$/).textContent;
    const before = zoom();
    await userEvent.keyboard('+');
    expect(zoom()).not.toBe(before);
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('shows the error and the source when Mermaid cannot draw', async () => {
    show('graph broken');
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('The diagram cannot be drawn');
    expect(alert).toHaveTextContent('Parse error on line 1');
    expect(alert).toHaveTextContent('graph broken');
  });
});
