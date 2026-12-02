import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import VideoInput from '../downloader/VideoInput';

describe('VideoInput', () => {
  it('shows Open in Playlist action for valid playlist URLs and invokes callback', () => {
    const onSubmit = vi.fn();
    const onClear = vi.fn();
    const onOpenPlaylist = vi.fn();

    render(
      <VideoInput
        onSubmit={onSubmit}
        isLoading={false}
        error={null}
        onClear={onClear}
        onOpenPlaylist={onOpenPlaylist}
      />
    );

    const input = screen.getByPlaceholderText(/Paste a supported HTTPS video URL/i);
    expect(screen.queryByRole('button', { name: 'Open in Playlist' })).not.toBeInTheDocument();

    fireEvent.change(input, {
      target: { value: ' https://www.youtube.com/watch?v=abc&list=PL999 ' },
    });

    const openBtn = screen.getByRole('button', { name: 'Open in Playlist' });
    fireEvent.click(openBtn);
    expect(onOpenPlaylist).toHaveBeenCalledWith('https://www.youtube.com/watch?v=abc&list=PL999');

    // Escape clears URL and calls onClear
    fireEvent.keyDown(input, { key: 'Escape' });
    expect((input as HTMLInputElement).value).toBe('');
    expect(onClear).toHaveBeenCalledTimes(1);
    expect(screen.getByRole('button', { name: 'Paste URL from clipboard' })).toBeInTheDocument();
  });
});
