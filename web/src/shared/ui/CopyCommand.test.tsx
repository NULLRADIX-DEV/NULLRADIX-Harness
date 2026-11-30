import { render, screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { CopyCommand } from './CopyCommand';

afterEach(() => {
  vi.restoreAllMocks();
});

describe('CopyCommand', () => {
  it('copies the command and says so', async () => {
    const user = userEvent.setup();
    const write = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue(undefined);
    render(<CopyCommand command="/nullradix:question ARC-Q0001" />);

    await user.click(screen.getByRole('button', { name: 'Copy' }));

    expect(write).toHaveBeenCalledWith('/nullradix:question ARC-Q0001');
    expect(await screen.findByRole('button', { name: 'Copied' })).toBeInTheDocument();
  });

  it('says when the browser refused to copy', async () => {
    const user = userEvent.setup();
    vi.spyOn(navigator.clipboard, 'writeText').mockRejectedValue(new Error('denied'));
    render(<CopyCommand command="claude --resume abc" />);

    await user.click(screen.getByRole('button', { name: 'Copy' }));

    expect(await screen.findByRole('button', { name: 'Copy failed' })).toBeInTheDocument();
  });
});
