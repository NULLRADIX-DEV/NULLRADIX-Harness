import { screen, waitFor } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { boardServer } from '../../test/boardServer';
import { json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { COUNT_CAP, formatCount } from './navCounts';

function inboxOf(total: number, question = 0) {
  return json(200, { counts: { question }, items: [], orderVersion: 1, total });
}

describe('formatCount', () => {
  it('caps large counts', () => {
    expect(formatCount(7)).toBe('7');
    expect(formatCount(COUNT_CAP)).toBe('99');
    expect(formatCount(120)).toBe('99+');
  });
});

describe('nav counts', () => {
  it('hides a zero count and keeps the link name', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(0));
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Inbox' });
    await waitFor(() => {
      expect(api.requests('GET /api/v1/me/inbox')).not.toHaveLength(0);
    });
    expect(link.querySelector('.nav-count')).toBeNull();
    expect(link).not.toHaveAttribute('aria-describedby');
  });

  it('shows the inbox total and describes it without changing the name', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(7));
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Inbox' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('7');
    });
    expect(link).toHaveAccessibleDescription('7 waiting');
  });

  it('caps the inbox total at 99+', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(120));
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Inbox' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('99+');
    });
  });

  it('counts the open questions from the inbox', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(5, 3));
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Questions' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('3');
    });
  });

  it('counts the memory proposals and caps a full page', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(0));
    api.set('GET /api/v1/memory', () =>
      json(200, { items: [{}, {}, {}], more: false, next: null }),
    );
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Memory' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('3');
    });
    expect(api.requests('GET /api/v1/memory')[0]?.url).toContain('state=proposed');
  });

  it('shows 99+ when more proposals wait than a page holds', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(0));
    api.set('GET /api/v1/memory', () => json(200, { items: [], more: true, next: 'c' }));
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Memory' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('99+');
    });
  });
});
