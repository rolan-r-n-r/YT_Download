import { useState } from 'react';
import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { DEFAULT_ADVANCED_OPTIONS, DEFAULT_SUBTITLE_OPTIONS } from '../../types/download';
import type { SubtitleOptions, VideoInfo } from '../../types/video';
import FormatSelector from '../downloader/FormatSelector';

const SAMPLE_VIDEO: VideoInfo = {
  videoId: 'vid-1',
  title: 'Test Video',
  uploader: 'Test Channel',
  duration: 120,
  thumbnail: '',
  description: '',
  formats: [
    {
      formatId: '137',
      ext: 'mp4',
      quality: '1080p',
      filesize: 90 * 1024 * 1024,
      vcodec: 'avc1.640028',
      acodec: 'none',
    },
    {
      formatId: '248',
      ext: 'webm',
      quality: '1080p',
      filesize: 50 * 1024 * 1024,
      vcodec: 'vp9',
      acodec: 'none',
    },
    {
      formatId: '140',
      ext: 'm4a',
      quality: 'unknown',
      filesize: 10 * 1024 * 1024,
      vcodec: 'none',
      acodec: 'mp4a.40.2',
    },
    {
      formatId: '22',
      ext: 'mp4',
      quality: '720p',
      filesize: 45 * 1024 * 1024,
      vcodec: 'avc1.64001F',
      acodec: 'mp4a.40.2',
    },
  ],
  availableQualities: ['1080p', '720p'],
  subtitles: {
    fr: [{ ext: 'vtt', url: 'https://example.com/fr.vtt', name: 'French' }],
  },
  automaticCaptions: {},
};

describe('FormatSelector', () => {
  it('displays codec-aware filesize estimates on quality buttons, syncs audioOnly toggle, and toggles subtitle modes', () => {
    function Wrapper() {
      const [audioOnly, setAudioOnly] = useState(false);
      const [quality, setQuality] = useState('1080p');
      const [subtitleOptions, setSubtitleOptions] = useState<SubtitleOptions>({
        ...DEFAULT_SUBTITLE_OPTIONS,
        enabled: true,
        mode: 'embed',
        language: 'nonexistent-lang',
      });
      const [advanced, setAdvanced] = useState(DEFAULT_ADVANCED_OPTIONS);

      return (
        <div>
          <span data-testid="subs-state">
            {subtitleOptions.enabled ? subtitleOptions.mode : 'off'}:{subtitleOptions.language}
          </span>
          <FormatSelector
            videoInfo={SAMPLE_VIDEO}
            audioOnly={audioOnly}
            setAudioOnly={setAudioOnly}
            quality={quality}
            setQuality={setQuality}
            subtitleOptions={subtitleOptions}
            setSubtitleOptions={setSubtitleOptions}
            advanced={advanced}
            setAdvanced={setAdvanced}
            disabled={false}
          />
        </div>
      );
    }

    render(<Wrapper />);

    // Stale language is automatically normalized to an available track ('fr')
    expect(screen.getByTestId('subs-state')).toHaveTextContent('embed:fr');

    // VideoFormat.filesize estimates are displayed on quality buttons (1080p = 90MB + 10MB audio; 720p = 45MB muxed)
    expect(screen.getByText('~100.0 MB')).toBeInTheDocument();
    expect(screen.getByText('~45.0 MB')).toBeInTheDocument();

    // Selecting VP9 recalculates 1080p filesize estimate using VP9 stream + audio (50MB + 10MB = 60MB)
    fireEvent.click(screen.getByRole('button', { name: 'VP9' }));
    expect(screen.getByText('~60.0 MB')).toBeInTheDocument();

    // Switching subtitle mode to Sidecar updates state
    fireEvent.click(screen.getByRole('button', { name: 'Sidecar (.srt)' }));
    expect(screen.getByTestId('subs-state')).toHaveTextContent('sidecar:fr');

    // Enabling Audio Only automatically disables subtitles and shows Audio Format controls
    fireEvent.click(screen.getByRole('button', { name: 'Audio Only' }));
    expect(screen.getByTestId('subs-state')).toHaveTextContent('off:fr');
    expect(screen.getByText('Audio Format')).toBeInTheDocument();
  });
});
