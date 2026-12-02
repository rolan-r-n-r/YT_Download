import React, { useCallback, useEffect, useRef, useState } from 'react';
import { Box, Container, Typography } from '@mui/material';
import { useLocation, useNavigate } from 'react-router-dom';
import toast from 'react-hot-toast';

import VideoInput from '../components/downloader/VideoInput';
import VideoPreview from '../components/downloader/VideoPreview';
import FormatSelector from '../components/downloader/FormatSelector';
import { useDownload } from '../hooks/useDownload';
import { useSettingsStore } from '../store/settingsStore';
import type { SubtitleOptions } from '../types/video';
import { DEFAULT_ADVANCED_OPTIONS, DEFAULT_SUBTITLE_OPTIONS, type AdvancedOptions } from '../types/download';
import { extractErrorMessage } from '../utils/errors';

const DownloadPage: React.FC = () => {
  const navigate = useNavigate();
  const location = useLocation();
  const { videoInfo, isFetching, fetchError, fetchVideoInfo, queueDownload, clearVideoInfo } =
    useDownload();

  const savedPrefs = useSettingsStore((s) => s.downloadPreferences);
  const setDownloadPreferences = useSettingsStore((s) => s.setDownloadPreferences);

  const [audioOnly, setAudioOnlyState] = useState(savedPrefs.audioOnly);
  const [quality, setQualityState] = useState(savedPrefs.quality);
  const [subtitleOptions, setSubtitleOptions] = useState<SubtitleOptions>(DEFAULT_SUBTITLE_OPTIONS);
  const [advanced, setAdvancedState] = useState<AdvancedOptions>(() => ({
    ...DEFAULT_ADVANCED_OPTIONS,
    videoCodec: savedPrefs.videoCodec,
    audioFormat: savedPrefs.audioFormat,
    audioQuality: savedPrefs.audioQuality,
    embedThumbnail: savedPrefs.embedThumbnail,
  }));
  const [isQueuing, setIsQueuing] = useState(false);

  const setAudioOnly = useCallback(
    (next: boolean) => {
      setAudioOnlyState(next);
      setDownloadPreferences({ audioOnly: next });
    },
    [setDownloadPreferences]
  );

  const setQuality = useCallback(
    (next: string) => {
      setQualityState(next);
      setDownloadPreferences({ quality: next });
    },
    [setDownloadPreferences]
  );

  const setAdvanced = useCallback(
    (next: AdvancedOptions) => {
      setAdvancedState(next);
      setDownloadPreferences({
        videoCodec: next.videoCodec,
        audioFormat: next.audioFormat,
        audioQuality: next.audioQuality,
        embedThumbnail: next.embedThumbnail,
      });
    },
    [setDownloadPreferences]
  );

  // Store the URL the user submitted — needed for download since VideoInfo
  // only contains the video ID, not the original platform URL.
  // Constructing https://youtube.com/watch?v=<ID> here was the root cause of
  // "Incomplete YouTube ID" errors for Vimeo and other platforms.
  const [fetchedUrl, setFetchedUrl] = useState('');
  const [prefillUrl, setPrefillUrl] = useState<string | undefined>(undefined);

  const handleFetch = useCallback(async (url: string) => {
    setFetchedUrl('');
    const info = await fetchVideoInfo(url);
    if (info) {
      setFetchedUrl(url); // set only when the matching request resolves
      if (info.availableQualities.length > 0) {
        // Keep the user's persisted quality when available; otherwise fall back cleanly.
        const currentQuality = useSettingsStore.getState().downloadPreferences.quality;
        if (!info.availableQualities.includes(currentQuality)) {
          const preferred = ['1080p', '720p', '480p'];
          const fallback = preferred.find((q) => info.availableQualities.includes(q));
          setQuality(fallback || info.availableQualities[0] || 'best');
        }
      } else {
        setQuality('best');
      }
      const availableLangs = [
        ...Object.keys(info.subtitles),
        ...Object.keys(info.automaticCaptions),
      ];
      const nextLang =
        availableLangs.length === 0
          ? 'en'
          : availableLangs.includes(subtitleOptions.language)
          ? subtitleOptions.language
          : availableLangs.includes('en')
          ? 'en'
          : availableLangs[0];
      if (nextLang !== subtitleOptions.language) {
        setSubtitleOptions((prev) => ({ ...prev, language: nextLang }));
      }
    }
  }, [fetchVideoInfo, setQuality, subtitleOptions.language]);

  const handledRedownloadRef = useRef<string | null>(null);
  useEffect(() => {
    const state = location.state as { redownloadUrl?: string } | null;
    const routed = state?.redownloadUrl?.trim();
    if (!routed || handledRedownloadRef.current === routed) return;
    handledRedownloadRef.current = routed;
    setPrefillUrl(routed);
    void handleFetch(routed);
  }, [location.state, handleFetch]);

  const handleDownload = async () => {
    if (!videoInfo || !fetchedUrl) return;
    setIsQueuing(true);
    try {
      // Use the original URL — never reconstruct from videoId which is platform-specific
      await queueDownload({ url: fetchedUrl, quality, audioOnly, subtitleOptions, advanced });
      toast.success('Added to download queue!', { icon: '✅' });
      navigate('/queue');
    } catch (err) {
      toast.error(extractErrorMessage(err, 'Failed to start download'));
    } finally {
      setIsQueuing(false);
    }
  };

  return (
    <Container maxWidth="md" sx={{ py: 5 }}>
      {/* Hero header */}
      <Box textAlign="center" mb={5}>
        <Typography
          variant="h3"
          component="h1"
          color="primary"
          sx={{
            mb: 1.5,
            letterSpacing: '1px',
            textShadow: '3px 3px 0px rgba(0,0,0,0.2)',
            transform: 'rotate(-2deg)',
            display: 'inline-block',
          }}
        >
          Download Anything!
        </Typography>
        <Typography
          variant="h6"
          color="text.secondary"
          maxWidth={500}
          mx="auto"
          sx={{ fontFamily: 'Patrick Hand', transform: 'rotate(0.5deg)', display: 'block' }}
        >
          Paste an HTTPS URL from YouTube, Vimeo, SoundCloud, Twitch, TikTok, Bilibili, and more. Runs locally on your device — no server, no cloud.
        </Typography>
      </Box>

      {/* URL Input */}
      <Box
        className="wobbly-card"
        sx={{
          p: 3,
          mb: 4,
          transform: 'rotate(1deg)',
        }}
      >
        <VideoInput
          onSubmit={handleFetch}
          isLoading={isFetching}
          error={fetchError}
          onClear={() => {
            clearVideoInfo();
            setFetchedUrl('');
          }}
          onOpenPlaylist={(playlistUrl) => navigate('/playlist', { state: { playlistUrl } })}
          externalUrl={prefillUrl}
        />
      </Box>

      {/* Video info + controls */}
      {videoInfo && (
        <Box
          className="wobbly-card sketch-reveal"
          sx={{
            p: 3,
            display: 'flex',
            flexDirection: 'column',
            gap: 3,
            transform: 'rotate(-0.5deg)',
          }}
        >
          <VideoPreview videoInfo={videoInfo} />

          <Box
            sx={{
              borderBottom: '2px dashed',
              borderBottomColor: 'text.primary',
              opacity: 0.25,
            }}
          />

          <FormatSelector
            videoInfo={videoInfo}
            audioOnly={audioOnly}
            setAudioOnly={setAudioOnly}
            quality={quality}
            setQuality={setQuality}
            subtitleOptions={subtitleOptions}
            setSubtitleOptions={setSubtitleOptions}
            advanced={advanced}
            setAdvanced={setAdvanced}
            disabled={isQueuing}
          />

          {/* Download button */}
          <Box
            component="button"
            className="sketch-button"
            onClick={handleDownload}
            disabled={isQueuing}
            sx={{
              py: 1.5,
              mt: 2,
              width: '100%',
            }}
          >
            {isQueuing
              ? 'Adding to queue…'
              : `Download ${audioOnly ? `Audio (${advanced.audioFormat.toUpperCase()})` : `${quality} Video`}`}
          </Box>
        </Box>
      )}
    </Container>
  );
};

export default DownloadPage;
