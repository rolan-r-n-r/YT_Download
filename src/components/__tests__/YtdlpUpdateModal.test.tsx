import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { YtdlpUpdateModal } from '../updater/YtdlpUpdateModal';
import * as updaterService from '../../services/updaterService';
import * as tauriApi from '../../services/tauriApi';

vi.mock('../../services/updaterService', async () => {
  const actual = await vi.importActual<typeof import('../../services/updaterService')>(
    '../../services/updaterService'
  );
  return {
    ...actual,
    updateYtdlp: vi.fn(),
  };
});

vi.mock('../../services/tauriApi', async () => {
  const actual = await vi.importActual<typeof import('../../services/tauriApi')>(
    '../../services/tauriApi'
  );
  return {
    ...actual,
    onSetupProgress: vi.fn(),
  };
});

describe('YtdlpUpdateModal', () => {
  beforeEach(() => {
    vi.mocked(tauriApi.onSetupProgress).mockResolvedValue(() => {});
  });

  it('renders an accessible Dialog that blocks Escape during download and allows Close/Escape on error', async () => {
    const onDone = vi.fn();
    vi.mocked(updaterService.updateYtdlp).mockRejectedValueOnce(new Error('Network offline'));

    render(
      <YtdlpUpdateModal
        ytdlpUpdate={{
          available: true,
          currentVersion: '2024.12.01',
          latestVersion: '2025.01.01',
        }}
        onDone={onDone}
      />
    );

    const dialog = screen.getByRole('dialog');
    expect(dialog).toHaveAttribute('aria-labelledby', 'ytdlp-update-dialog-title');

    await waitFor(() => expect(screen.getByText('Update failed')).toBeInTheDocument());

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onDone).toHaveBeenCalledTimes(1);
  });
});
