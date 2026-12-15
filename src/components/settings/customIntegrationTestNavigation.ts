import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';

const steps = ['Describe', 'Review', 'Connect', 'Test', 'Activate'] as const;

export async function integrationStep(step: typeof steps[number]) {
  await userEvent.click(screen.getByRole('button', { name: `Step ${steps.indexOf(step) + 1}: ${step}` }));
  const summaries = step === 'Describe' ? ['Documentation options', 'Upload or paste documentation', 'Import without AI', 'Conversation history']
    : step === 'Review' ? ['Source evidence and diagnostics', 'Catalog details']
      : step === 'Connect' ? ['Confirm your API address', /^API address:/, 'API address and server options', 'Endpoint details', 'How connection changes work', 'Custom server certificates']
        : step === 'Activate' ? ['Network Architect permissions'] : [];
  for (const summary of summaries) {
    if (screen.queryByText(summary, { selector: 'summary', exact: true })) await integrationDetails(summary);
  }
}

export async function integrationDetails(summary: string | RegExp) {
  for (const control of screen.getAllByText(summary, { selector: 'summary', exact: true })) {
    if (!control.closest('[hidden]') && !control.closest('details')?.open) await userEvent.click(control);
  }
}
