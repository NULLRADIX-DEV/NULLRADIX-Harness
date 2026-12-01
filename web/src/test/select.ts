import { screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';

// Opens the select and picks the option with this label, as a person does with the mouse.
export async function choose(select: HTMLElement, label: string | RegExp): Promise<void> {
  await userEvent.click(select);
  await userEvent.click(await screen.findByRole('option', { name: label }));
}
