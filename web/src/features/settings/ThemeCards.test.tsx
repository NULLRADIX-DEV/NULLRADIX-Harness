import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { render, screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { THEME_LABELS, THEME_MODES } from '../../shared/lib/theme';
import { themeEntry } from '../../test/renderThemed';
import { ThemeCards } from './ThemeCards';

function card(name: string) {
  const radio = screen.getByRole('radio', { name });
  const label = radio.closest('label');
  if (!label) throw new Error(`the card of ${name} is missing`);
  return label;
}

describe('ThemeCards', () => {
  it('shows a card for every built-in theme, in the order of the modes', () => {
    render(<ThemeCards mode="nullradix" installed={[]} onChoose={vi.fn()} />);
    const titles = screen
      .getAllByRole('radio')
      .map((radio) => radio.closest('label')?.querySelector('strong')?.textContent);
    expect(titles).toEqual(THEME_MODES.map((mode) => THEME_LABELS[mode]));
    for (const mode of THEME_MODES) {
      const label = card(THEME_LABELS[mode]);
      expect(within(label).getByText('Built in')).toBeInTheDocument();
    }
  });

  it('draws a small interface in the theme colors, split for System', () => {
    render(<ThemeCards mode="nullradix" installed={[]} onChoose={vi.fn()} />);
    expect(card('Light').querySelectorAll('.mini-ui')).toHaveLength(1);
    expect(card('System').querySelectorAll('.mini-ui.split')).toHaveLength(1);
    expect(card('System').querySelectorAll('.mini-ui')).toHaveLength(2);
    expect(within(card('System')).getByText('Follows system')).toBeInTheDocument();
    expect(within(card('Dark')).getByText('Dark', { selector: '.theme-chip' })).toBeInTheDocument();
  });

  it('marks the current theme and applies another one on a click', async () => {
    const onChoose = vi.fn();
    render(<ThemeCards mode="light" installed={[]} onChoose={onChoose} />);
    expect(screen.getByRole('radio', { name: 'Light' })).toBeChecked();
    expect(card('Light')).toHaveClass('active');
    expect(within(card('Light')).getByText('current')).toBeInTheDocument();
    expect(within(card('Dark')).queryByText('current')).toBeNull();

    await userEvent.click(screen.getByRole('radio', { name: 'Dark' }));
    expect(onChoose).toHaveBeenCalledExactlyOnceWith('dark');
  });

  it('shows an installed theme with its image, author, version and features', () => {
    const night = themeEntry('night-blue', {
      name: 'Night Blue',
      author: 'Ada',
      packageVersion: '1.2.0',
      previewUrl: '/api/v1/themes/night-blue/files/preview.png',
      claudeTheme: true,
      hasCode: true,
    });
    render(<ThemeCards mode="nullradix" installed={[night]} onChoose={vi.fn()} />);
    const label = card('Night Blue');
    expect(within(label).getByRole('img', { name: 'Preview of Night Blue' })).toHaveAttribute(
      'src',
      '/api/v1/themes/night-blue/files/preview.png',
    );
    expect(label.querySelector('.mini-ui')).toBeNull();
    expect(within(label).getByText('Ada - v1.2.0')).toBeInTheDocument();
    expect(within(label).getByText('Installed')).toBeInTheDocument();
    expect(within(label).getByText('Claude')).toBeInTheDocument();
    expect(within(label).getByText('With code')).toBeInTheDocument();
    expect(within(label).queryByText('Built in')).toBeNull();
  });

  it('draws an installed theme without an image from its scheme and start color', () => {
    const plain = themeEntry('plain', {
      name: 'Plain',
      colorScheme: 'light',
      startColor: '#123456',
      previewUrl: null,
      claudeTheme: false,
      hasCode: false,
    });
    render(<ThemeCards mode="nullradix" installed={[plain]} onChoose={vi.fn()} />);
    const label = card('Plain');
    expect(within(label).queryByRole('img')).toBeNull();
    expect(label.querySelector<HTMLElement>('.mini-ui')?.style.getPropertyValue('--bg')).toBe(
      '#123456',
    );
    expect(within(label).queryByText('Claude')).toBeNull();
    expect(within(label).queryByText('With code')).toBeNull();
    expect(within(label).getByText('Light', { selector: '.theme-chip' })).toBeInTheDocument();
  });

  it('shows no card twice when an installed theme has the id of a built-in one', () => {
    render(
      <ThemeCards
        mode="light"
        installed={[themeEntry('light', { name: 'Imposter' })]}
        onChoose={vi.fn()}
      />,
    );
    expect(screen.queryByRole('radio', { name: 'Imposter' })).toBeNull();
    expect(screen.getAllByRole('radio')).toHaveLength(THEME_MODES.length);
  });

  it('names the group Theme', () => {
    render(<ThemeCards mode="nullradix" installed={[]} onChoose={vi.fn()} />);
    expect(screen.getByRole('radiogroup', { name: 'Theme' })).toBeInTheDocument();
  });

  it('takes every color from variables.css through the look it names', () => {
    const night = themeEntry('night-blue', { name: 'Night Blue', previewUrl: null });
    const { container } = render(
      <ThemeCards mode="nullradix" installed={[night]} onChoose={vi.fn()} />,
    );
    const css = readFileSync(
      resolve(import.meta.dirname, '../../app/styles/variables.css'),
      'utf8',
    );
    const looks = new Set<string>();
    for (const preview of container.querySelectorAll('.mini-ui')) {
      for (const name of ['data-preview-theme', 'data-preview-mode']) {
        const value = preview.getAttribute(name);
        if (value) looks.add(`[${name}='${value}']`);
      }
    }
    expect(looks.size).toBeGreaterThan(2);
    for (const selector of looks) expect(css).toContain(selector);
    expect(card('Light').querySelector('.mini-ui')).not.toHaveAttribute('style');
  });
});
