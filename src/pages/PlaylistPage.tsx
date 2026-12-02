import React, { useCallback, useEffect, useState, useRef } from 'react';
import {
  Box, Container, Typography, TextField, InputAdornment,
  IconButton, CircularProgress, Checkbox, Chip,
} from '@mui/material';
import { useVirtualizer } from '@tanstack/react-virtual';
import { measureNonZeroElement, observeNonZeroRect } from '../utils/virtualizer';
import { Link as LinkIcon, Clear as ClearIcon, ContentPaste as PasteIcon, Add as AddIcon } from '@mui/icons-material';
import { getPlaylistInfo } from '../services/tauriApi';
import { enqueueDownloadJob } from '../hooks/useDownload';
import { useQueueStore } from '../store/queueStore';
import FormatSelector from '../components/downloader/FormatSelector';
import { isValidUrl } from '../utils/validators';
import { formatDuration, truncate } from '../utils/formatters';
import { extractErrorMessage } from '../utils/errors';
import type { PlaylistInfo, SubtitleOptions, VideoInfo } from '../types/video';
import {
  DEFAULT_ADVANCED_OPTIONS,
  DEFAULT_SUBTITLE_OPTIONS,
  type AdvancedOptions,
} from '../types/download';
import toast from 'react-hot-toast';
import { useLocation, useNavigate } from 'react-router-dom';

/** Preset option descriptors shared with FormatSelector for playlist batch downloads. */
const PLAYLIST_FORMAT_INFO: VideoInfo = {
  videoId: 'playlist',
  title: 'Playlist Options',
  uploader: '',
  duration: 0,
  thumbnail: '',
  description: '',
  formats: [],
  availableQualities: ['best', '2160p', '1440p', '1080p', '720p', '480p', '360p'],
  subtitles: {
    en: [{ ext: 'vtt', name: 'English' }],
    es: [{ ext: 'vtt', name: 'Spanish' }],
    fr: [{ ext: 'vtt', name: 'French' }],
    de: [{ ext: 'vtt', name: 'German' }],
    ja: [{ ext: 'vtt', name: 'Japanese' }],
    hi: [{ ext: 'vtt', name: 'Hindi' }],
    all: [{ ext: 'vtt', name: 'All Languages' }],
  },
  automaticCaptions: {},
};

const PlaylistPage: React.FC = () => {
  const navigate = useNavigate();
  const location = useLocation();
  const addJob = useQueueStore((s) => s.addJob);

  const [url, setUrl] = useState('');
  const [playlistInfo, setPlaylistInfo] = useState<PlaylistInfo | null>(null);
  const [isFetching, setIsFetching] = useState(false);
  const [fetchError, setFetchError] = useState<string | null>(null);
  // Keyed by entry index, not id: some platforms return playlists with duplicate
  // video ids, which would collapse in a Set<string> and break selection.
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [audioOnly, setAudioOnly] = useState(false);
  const [quality, setQuality] = useState('1080p');
  const [subtitleOptions, setSubtitleOptions] = useState<SubtitleOptions>(DEFAULT_SUBTITLE_OPTIONS);
  const [advanced, setAdvanced] = useState<AdvancedOptions>(DEFAULT_ADVANCED_OPTIONS);
  const [isQueuing, setIsQueuing] = useState(false);
  const requestIdRef = useRef(0);
  const listParentRef = useRef<HTMLDivElement>(null);

  const entryCount = playlistInfo?.entries.length ?? 0;
  const rowVirtualizer = useVirtualizer({
    count: entryCount,
    getScrollElement: () => listParentRef.current,
    estimateSize: () => 52,
    overscan: 8,
    initialRect: { width: 700, height: 400 },
    observeElementRect: observeNonZeroRect,
    measureElement: measureNonZeroElement,
  });

  const handleFetch = useCallback(async (overrideUrl?: string) => {
    const trimmed = (overrideUrl ?? url).trim();
    if (!trimmed || !isValidUrl(trimmed)) {
      setFetchError('Please enter a valid playlist URL');
      return;
    }
    const reqId = ++requestIdRef.current;
    setIsFetching(true);
    setFetchError(null);
    setPlaylistInfo(null);
    setSelected(new Set());
    try {
      const info = await getPlaylistInfo(trimmed);
      if (reqId !== requestIdRef.current) return;
      setPlaylistInfo(info);
      // Select all by default
      setSelected(new Set(info.entries.map((_, i) => i)));
    } catch (err) {
      if (reqId !== requestIdRef.current) return;
      setFetchError(extractErrorMessage(err, 'Failed to fetch playlist info'));
    } finally {
      if (reqId === requestIdRef.current) {
        setIsFetching(false);
      }
    }
  }, [url]);

  // Accept quick hand-off from VideoInput ("Open in Playlist")
  const initialRoutedUrlRef = useRef<string | null>(null);
  useEffect(() => {
    const state = location.state as { playlistUrl?: string } | null;
    const routed = state?.playlistUrl?.trim();
    if (!routed || initialRoutedUrlRef.current === routed) return;
    initialRoutedUrlRef.current = routed;
    setUrl(routed);
    void handleFetch(routed);
  }, [location.state, handleFetch]);

  const toggleItem = (idx: number) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(idx)) next.delete(idx);
      else next.add(idx);
      return next;
    });
  };

  const toggleAll = () => {
    if (!playlistInfo) return;
    if (selected.size === playlistInfo.entries.length) {
      setSelected(new Set());
    } else {
      setSelected(new Set(playlistInfo.entries.map((_, i) => i)));
    }
  };

  const handleQueueSelected = async () => {
    if (!playlistInfo || selected.size === 0) return;
    setIsQueuing(true);
    const toQueue = playlistInfo.entries.filter((_, i) => selected.has(i));
    let queued = 0;
    let failed = 0;
    let lastError = '';
    for (const item of toQueue) {
      try {
        await enqueueDownloadJob(addJob, {
          url: item.url,
          quality,
          audioOnly,
          subtitleOptions,
          advanced,
          title: item.title,
          thumbnail: item.thumbnail,
          uploader: item.uploader || playlistInfo.uploader,
          duration: item.duration,
        });
        queued++;
      } catch (err) {
        failed++;
        lastError = extractErrorMessage(err, 'Failed to queue item');
      }
    }
    setIsQueuing(false);
    if (queued > 0 && failed === 0) {
      toast.success(`${queued} item${queued !== 1 ? 's' : ''} added to queue!`);
      navigate('/queue');
    } else if (queued > 0 && failed > 0) {
      toast.error(`Added ${queued} item(s), but ${failed} failed: ${lastError}`);
      navigate('/queue');
    } else if (failed > 0) {
      toast.error(`Failed to add ${failed} item(s): ${lastError}`);
    }
  };

  return (
    <Container maxWidth="md" sx={{ py: 5 }}>
      <Typography variant="h4" fontWeight={800} color="primary" letterSpacing="-0.02em" mb={1} sx={{ fontFamily: 'Kalam', transform: 'rotate(-2deg)' }}>
        Playlist Download
      </Typography>
      <Typography variant="h6" color="text.secondary" mb={4} sx={{ fontFamily: 'Patrick Hand' }}>
        Paste a YouTube playlist URL, select items, and queue them all at once.
      </Typography>

      {/* URL input */}
      <Box className="wobbly-card" sx={{ p: 3, mb: 3, transform: 'rotate(1deg)' }}>
        <TextField
          fullWidth value={url}
          onChange={(e) => { setUrl(e.target.value); setFetchError(null); }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') void handleFetch();
            if (e.key === 'Escape' && url) {
              e.preventDefault();
              requestIdRef.current += 1;
              setIsFetching(false);
              setUrl('');
              setPlaylistInfo(null);
              setFetchError(null);
            }
          }}
          placeholder="https://www.youtube.com/playlist?list=..."
          error={!!fetchError}
          helperText={fetchError || ' '}
          disabled={isFetching}
          InputProps={{
            startAdornment: <InputAdornment position="start"><LinkIcon sx={{ color: 'text.secondary', fontSize: 20 }} /></InputAdornment>,
            endAdornment: url ? (
              <InputAdornment position="end">
                <IconButton
                  size="small"
                  aria-label="Clear playlist URL"
                  onClick={() => { requestIdRef.current += 1; setIsFetching(false); setUrl(''); setPlaylistInfo(null); setFetchError(null); }}
                  sx={{ color: 'text.secondary', '&:hover': { color: 'text.primary' } }}
                >
                  <ClearIcon fontSize="small" />
                </IconButton>
              </InputAdornment>
            ) : (
              <InputAdornment position="end">
                <IconButton
                  size="small"
                  aria-label="Paste playlist URL from clipboard"
                  onClick={async () => {
                  try {
                    const t = await navigator.clipboard.readText();
                    if (t) setUrl(t.trim());
                  } catch {
                    toast.error('Clipboard read was denied');
                  }
                }}
                  sx={{ color: 'text.secondary', '&:hover': { color: 'text.primary' } }}>
                  <PasteIcon fontSize="small" />
                </IconButton>
              </InputAdornment>
            ),
          }}
          sx={{
            '& .MuiOutlinedInput-root': {
              bgcolor: 'transparent', fontFamily: 'Patrick Hand', fontSize: '1.2rem',
              transition: 'all 0.2s ease',
              '& fieldset': { 
                borderColor: fetchError ? '#EF4444' : 'text.primary',
                borderWidth: 2, borderStyle: 'solid',
                borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
                transition: 'all 0.2s ease',
              },
              '&:hover fieldset': { borderColor: fetchError ? '#EF4444' : 'primary.main' },
              '&.Mui-focused fieldset': { borderColor: fetchError ? '#EF4444' : 'primary.main', borderWidth: 3 },
            },
            '& .MuiFormHelperText-root': { color: fetchError ? '#EF4444' : 'transparent', ml: 0.5, fontFamily: 'Patrick Hand' },
          }}
        />

        <Box component="button" className="sketch-button" onClick={() => void handleFetch()} disabled={isFetching || !url.trim()} sx={{
          mt: 2, width: '100%', py: 1.5,
          display: 'flex', alignItems: 'center', justifyContent: 'center', gap: 1,
        }}>
          {isFetching ? <><CircularProgress size={16} sx={{ color: 'text.secondary' }} /> Fetching playlist…</> : 'Fetch Playlist'}
        </Box>
      </Box>

      {/* Playlist items */}
      {playlistInfo && (
        <Box className="sketch-reveal">
            {/* Playlist header */}
            <Box className="tape-decoration relative" sx={{ p: 2.5, bgcolor: 'background.paper', border: '2px solid', borderColor: 'text.primary', borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px', mb: 2, transform: 'rotate(-0.5deg)', boxShadow: '4px 4px 0 0 rgba(45,45,45,0.85)' }}>
              <Box display="flex" alignItems="center" justifyContent="space-between">
                <Box>
                  <Typography variant="h6" fontWeight={700} color="text.primary" sx={{ fontFamily: 'Kalam' }}>
                    {truncate(playlistInfo.title, 60)}
                  </Typography>
                  <Typography variant="caption" color="text.secondary" sx={{ fontFamily: 'Patrick Hand', fontSize: '1rem' }}>
                    {playlistInfo.uploader} · {playlistInfo.entryCount} videos
                  </Typography>
                </Box>
                <Chip
                  label={`${selected.size} selected`}
                  size="small"
                  sx={{ bgcolor: 'transparent', color: 'primary.main', border: '2px solid', borderColor: 'primary.main', borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px', fontFamily: 'Patrick Hand', fontSize: '0.9rem' }}
                />
              </Box>

              {/* Full quality/audio/codec/subtitle options via shared FormatSelector */}
              <Box mt={2.5} pt={2} sx={{ borderTop: '2px dashed', borderTopColor: 'divider' }}>
                <FormatSelector
                  videoInfo={PLAYLIST_FORMAT_INFO}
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
              </Box>
            </Box>

            {/* Select all + items */}
            <Box className="wobbly-card" sx={{ p: 2, mb: 2, transform: 'rotate(0.5deg)' }}>
              <Box display="flex" alignItems="center" gap={1} mb={1.5} pb={1.5} sx={{ borderBottom: '2px dashed', borderBottomColor: 'text.primary' }}>
                <Checkbox
                  checked={selected.size === playlistInfo.entries.length}
                  indeterminate={selected.size > 0 && selected.size < playlistInfo.entries.length}
                  onChange={toggleAll} size="small"
                  inputProps={{ 'aria-label': 'Select all playlist items' }}
                  sx={{ color: 'text.primary', '&.Mui-checked': { color: 'primary.main' }, p: 0 }}
                />
                <Typography variant="body1" color="text.primary" fontWeight={600} sx={{ fontFamily: 'Patrick Hand' }}>
                  Select all ({playlistInfo.entries.length} items)
                </Typography>
              </Box>

              <Box
                ref={listParentRef}
                data-testid="playlist-scroll-container"
                maxHeight={400}
                overflow="auto"
                sx={{ '&::-webkit-scrollbar': { width: 6 }, '&::-webkit-scrollbar-thumb': { bgcolor: 'rgba(0,0,0,0.1)', borderRadius: 2, '.dark-mode &': { bgcolor: 'rgba(255,255,255,0.1)' } } }}
              >
                <Box sx={{ height: `${rowVirtualizer.getTotalSize()}px`, width: '100%', position: 'relative' }}>
                  {rowVirtualizer.getVirtualItems().map((virtualRow) => {
                    const idx = virtualRow.index;
                    const item = playlistInfo.entries[idx];
                    if (!item) return null;
                    return (
                      <Box
                        key={virtualRow.key}
                        ref={rowVirtualizer.measureElement}
                        data-index={idx}
                        display="flex"
                        alignItems="center"
                        gap={1.5}
                        py={0.75}
                        sx={{
                          position: 'absolute',
                          top: 0,
                          left: 0,
                          width: '100%',
                          transform: `translateY(${virtualRow.start}px)`,
                          borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
                          px: 0.5,
                          cursor: 'pointer',
                          '&:hover': { bgcolor: 'rgba(0,0,0,0.05)', '.dark-mode &': { bgcolor: 'rgba(255,255,255,0.05)' } },
                        }}
                        tabIndex={0}
                        onClick={() => toggleItem(idx)}
                        onKeyDown={(e) => {
                          if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
                            e.preventDefault();
                            toggleItem(idx);
                          }
                        }}
                      >
                        <Checkbox
                          checked={selected.has(idx)} size="small"
                          inputProps={{ 'aria-label': `Select ${item.title}` }}
                          sx={{ color: 'text.secondary', '&.Mui-checked': { color: 'primary.main' }, p: 0, flexShrink: 0 }}
                          onClick={(e) => { e.stopPropagation(); toggleItem(idx); }}
                        />
                        <Typography variant="caption" color="text.secondary" sx={{ width: 28, flexShrink: 0, textAlign: 'right', fontFamily: 'Patrick Hand', fontSize: '1rem' }}>
                          {idx + 1}
                        </Typography>
                        {item.thumbnail && (
                          <Box component="img" src={item.thumbnail} alt={item.title}
                            sx={{ width: 48, height: 27, border: '2px solid', borderColor: 'text.primary', borderRadius: '2px', objectFit: 'cover', flexShrink: 0, opacity: selected.has(idx) ? 1 : 0.4 }} />
                        )}
                        <Box flex={1} minWidth={0}>
                          <Typography variant="body1" fontSize="1rem" fontWeight={500}
                            sx={{ opacity: selected.has(idx) ? 1 : 0.5, overflow: 'hidden', whiteSpace: 'nowrap', textOverflow: 'ellipsis', fontFamily: 'Patrick Hand' }}>
                            {item.title}
                          </Typography>
                          {item.duration && (
                            <Typography variant="caption" color="text.secondary" fontSize="0.8rem" sx={{ fontFamily: 'Patrick Hand' }}>
                              {formatDuration(item.duration)}
                            </Typography>
                          )}
                        </Box>
                      </Box>
                    );
                  })}
                </Box>
              </Box>
            </Box>

            {/* Queue button */}
            <Box component="button" className="sketch-button" onClick={handleQueueSelected}
              disabled={isQueuing || selected.size === 0}
              sx={{
                width: '100%', py: 1.5, mt: 2,
                display: 'flex', alignItems: 'center', justifyContent: 'center', gap: 1,
              }}>
              <AddIcon />
              {isQueuing ? 'Queuing…' : `Queue ${selected.size} Download${selected.size !== 1 ? 's' : ''}`}
            </Box>
        </Box>
      )}
    </Container>
  );
};

export default PlaylistPage;
