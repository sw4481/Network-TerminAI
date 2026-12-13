import { fireEvent, render, screen, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { HelpModal } from './HelpModal';

describe('issue #33 discoverable Agent Builder instructions', () => {
  it('opens the operating guide from Help search without changing the existing sections', () => {
    render(<HelpModal section="user-guide" onClose={vi.fn()} />);
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search help content' }), { target: { value: 'Agent Builder' } });
    fireEvent.click(screen.getByRole('button', { name: /Agent Builder/ }));
    const guide = within(screen.getByTestId('help-content-agent-builder'));
    expect(guide.getByRole('heading', { name: 'Agent Builder', level: 1 })).toBeInTheDocument();
    expect(guide.getByRole('heading', { name: 'Coverage is not execution support' })).toBeInTheDocument();
    expect(guide.getByRole('heading', { name: 'Credentials and server trust' })).toBeInTheDocument();
    expect(guide.getByRole('heading', { name: 'Exact changes and uncertain outcomes' })).toBeInTheDocument();
    expect(guide.getByRole('heading', { name: 'Revise without replacing the working version' })).toBeInTheDocument();
    expect(guide.getByRole('heading', { name: 'Limits and unsupported contracts' })).toBeInTheDocument();
    expect(guide.getByText(/A successful connection test verifies only the selected operation/)).toBeInTheDocument();
    expect(guide.getByText('I reviewed the supplied prose inventory and understand that exhaustiveness cannot be proven')).toBeInTheDocument();
  });
});
