import React, { useState, useCallback, useMemo } from 'react';
import { Box, Typography, LinearProgress, Tooltip, CircularProgress } from '@mui/material';
import type { SxProps, Theme } from '@mui/material';
import {
  FolderOpen,
  Cancel as CancelIcon,
  Replay as RetryIcon,
  PlayArrow as ResumeIcon,
  Pause as PauseIcon,
  ContentCopy as CopyIcon,
} from '@mui/icons-material';
import type { DownloadJob } from '../../types/download';
import { formatSpeed, formatDuration, truncate } from '../../utils/formatters';
import {
  cancelDownload,
  pauseDownload,
  resumeDownload,
  retryDownload,
  removeJob as removeJobCommand,
  IS_TAURI,
} from '../../services/tauriApi';
import { useQueueStore } from '../../store/queueStore';
import { extractErrorMessage, openContainingFolder } from '../../utils/errors';
import { SKETCH_BLUE, SKETCH_RADIUS } from '../../utils/sketchStyles';
import toast from 'react-hot-toast';

interface QueueItemProps {
  job: DownloadJob;
}

const STATUS_COLORS: Record<string, string> = {
  queued:     '#64748B',
  downloading: SKETCH_BLUE,
  merging:    '#8B5CF6',
  converting: '#8B5CF6',
  finalizing: '#8B5CF6',
  completed:  '#10B981',
  failed:     '#EF4444',
  cancelled:  '#6B7280',
  paused:     '#F59E0B',
};

const POSTPROCESS_STAGE_LABELS: Partial<Record<DownloadJob['status'], string>> = {
  merging: '⚙️ Merging with ffmpeg…',
  converting: '🎵 Converting audio…',
  finalizing: '✨ Finalizing metadata…',
};

const STATUS_LABELS: Record<string, string> = {
  queued:     '✏️ Queued',
  downloading:'⬇️ Downloading',
  merging:    '🎞️ Merging',
  converting: '🎞️ Converting',
  finalizing: '🎞️ Finalizing',
  completed:  '✅ Done',
  failed:     '❌ Failed',
  cancelled:  '🚫 Cancelled',
  paused:     '⏸️ Paused',
};

// Stable rotation derived from jobId chars — no random() in render
const getRotation = (jobId: string) => {
  const a = jobId.charCodeAt(0) % 2 === 0 ? -1 : 1;
  const b = (jobId.charCodeAt(1) ?? 48) % 3;
  return a * b * 0.6;
};

// Hoisted static sx styles so progress ticks don't re-allocate style objects
const CARD_BASE_SX: SxProps<Theme> = {
  position: 'relative',
  bgcolor: 'background.paper',
  borderRadius: SKETCH_RADIUS,
  border: '2px solid',
  borderColor: 'text.primary',
  boxShadow: '4px 4px 0 0 rgba(45,45,45,0.85)',
  '.dark-mode &': {
    boxShadow: '4px 4px 0 0 rgba(0,0,0,0.85)',
  },
  transition: 'transform 0.2s ease, box-shadow 0.2s ease',
  '&:hover': {
    transform: 'rotate(0deg) translateY(-2px)',
    boxShadow: '6px 6px 0 0 rgba(45,45,45,0.85)',
    '.dark-mode &': {
      boxShadow: '6px 6px 0 0 rgba(0,0,0,0.85)',
    },
  },
  fontFamily: 'Patrick Hand',
  p: 2,
};

const CARD_THUMBTACK_SX: SxProps<Theme> = {
  '&::after': {
    content: '""',
    position: 'absolute',
    top: 8,
    right: 14,
    width: 10,
    height: 10,
    background: 'radial-gradient(circle at 30% 30%, #ff4d4d, #b30000)',
    borderRadius: '50%',
    boxShadow: '1px 2px 3px rgba(0,0,0,0.4)',
    zIndex: 10,
    pointerEvents: 'none',
  },
};

const THUMB_FRAME_BASE_SX: SxProps<Theme> = {
  flexShrink: 0,
  bgcolor: '#fff',
  p: '4px',
  pb: '12px',
  border: '1px solid rgba(0,0,0,0.15)',
  boxShadow: '1px 2px 4px rgba(0,0,0,0.15)',
  borderRadius: '2px',
};

const THUMB_IMG_BASE_SX: SxProps<Theme> = {
  width: 64,
  height: 36,
  display: 'block',
  objectFit: 'cover',
};

const TITLE_BASE_SX: SxProps<Theme> = {
  overflow: 'hidden',
  whiteSpace: 'nowrap',
  textOverflow: 'ellipsis',
  flex: 1,
  fontFamily: 'Kalam',
  fontWeight: 700,
  fontSize: '1.1rem',
  lineHeight: 1.25,
};

const STATUS_BADGE_BASE_SX: SxProps<Theme> = {
  display: 'inline-flex',
  alignItems: 'center',
  gap: 0.4,
  px: 1.25,
  py: 0.3,
  fontSize: '0.72rem',
  fontFamily: 'Patrick Hand',
  fontWeight: 700,
  lineHeight: 1,
  bgcolor: 'transparent',
  borderRadius: SKETCH_RADIUS,
  flexShrink: 0,
  whiteSpace: 'nowrap',
  userSelect: 'none',
  transform: 'rotate(0.5deg)',
};

const META_CAPTION_SX: SxProps<Theme> = {
  fontFamily: 'Patrick Hand',
  fontSize: '0.85rem',
};

const PROGRESS_BAR_BASE_SX: SxProps<Theme> = {
  height: 8,
  borderRadius: SKETCH_RADIUS,
  bgcolor: 'rgba(0,0,0,0.08)',
  '.dark-mode &': { bgcolor: 'rgba(255,255,255,0.08)' },
  border: '1.5px solid',
  borderColor: 'text.primary',
};

const PROGRESS_CAPTION_SX: SxProps<Theme> = {
  fontFamily: 'Patrick Hand',
  fontSize: '0.8rem',
};

const ERROR_TEXT_SX: SxProps<Theme> = {
  color: '#EF4444',
  display: 'block',
  fontFamily: 'Patrick Hand',
  fontSize: '0.82rem',
  lineHeight: 1.35,
  userSelect: 'text',
  whiteSpace: 'pre-wrap',
  wordBreak: 'break-word',
};

const ERROR_ACTION_BTN_SX: SxProps<Theme> = {
  display: 'inline-flex',
  alignItems: 'center',
  gap: 0.35,
  px: 0.75,
  py: 0.15,
  cursor: 'pointer',
  bgcolor: 'transparent',
  color: 'text.secondary',
  border: '1px solid',
  borderColor: 'divider',
  borderRadius: SKETCH_RADIUS,
  fontFamily: 'Patrick Hand',
  fontSize: '0.75rem',
  '&:hover': {
    color: 'text.primary',
    borderColor: 'text.primary',
  },
};

const SPINNER_SX: SxProps<Theme> = {
  color: 'text.secondary',
  my: 0.25,
};

const ICON_SM_SX: SxProps<Theme> = { fontSize: 14 };

const OPEN_BTN_SX: SxProps<Theme> = {
  display: 'inline-flex',
  alignItems: 'center',
  gap: 0.5,
  px: 1,
  py: 0.4,
  cursor: 'pointer',
  bgcolor: 'transparent',
  color: '#10B981',
  border: '2px solid #10B981',
  borderRadius: SKETCH_RADIUS,
  boxShadow: '2px 2px 0 0 #10B981',
  fontFamily: 'Patrick Hand',
  fontSize: '0.75rem',
  fontWeight: 700,
  transition: 'all 0.15s ease',
  '&:hover': {
    transform: 'translate(-1px, -1px)',
    boxShadow: '3px 3px 0 0 #10B981',
  },
  '&:active': { transform: 'translate(1px, 1px)', boxShadow: 'none' },
};

const PAUSE_BTN_SX: SxProps<Theme> = {
  display: 'inline-flex',
  alignItems: 'center',
  cursor: 'pointer',
  p: 0.5,
  bgcolor: 'transparent',
  color: '#F59E0B',
  border: '2px solid #F59E0B',
  borderRadius: SKETCH_RADIUS,
  boxShadow: '2px 2px 0 0 #F59E0B',
  transition: 'all 0.15s ease',
  '&:hover': { transform: 'rotate(5deg) translate(-1px,-1px)', boxShadow: '3px 3px 0 0 #F59E0B' },
  '&:active': { transform: 'translate(1px,1px)', boxShadow: 'none' },
};

const MERGING_PAUSE_BOX_SX: SxProps<Theme> = {
  display: 'inline-flex',
  alignItems: 'center',
  p: 0.5,
  color: 'rgba(139,92,246,0.4)',
  border: '2px solid rgba(139,92,246,0.3)',
  borderRadius: SKETCH_RADIUS,
  cursor: 'not-allowed',
};

const CANCEL_BTN_SX: SxProps<Theme> = {
  display: 'inline-flex',
  alignItems: 'center',
  cursor: 'pointer',
  p: 0.5,
  bgcolor: 'transparent',
  color: '#EF4444',
  border: '2px solid #EF4444',
  borderRadius: SKETCH_RADIUS,
  boxShadow: '2px 2px 0 0 #EF4444',
  transition: 'all 0.15s ease',
  '&:hover': { transform: 'rotate(-5deg) translate(-1px,-1px)', boxShadow: '3px 3px 0 0 #EF4444' },
  '&:active': { transform: 'translate(1px,1px)', boxShadow: 'none' },
};

const RESUME_BTN_SX: SxProps<Theme> = {
  display: 'inline-flex',
  alignItems: 'center',
  cursor: 'pointer',
  p: 0.5,
  bgcolor: 'transparent',
  color: SKETCH_BLUE,
  border: `2px solid ${SKETCH_BLUE}`,
  borderRadius: SKETCH_RADIUS,
  boxShadow: `2px 2px 0 0 ${SKETCH_BLUE}`,
  transition: 'all 0.15s ease',
  '&:hover': { transform: 'rotate(5deg) translate(-1px,-1px)', boxShadow: `3px 3px 0 0 ${SKETCH_BLUE}` },
  '&:active': { transform: 'translate(1px,1px)', boxShadow: 'none' },
};

const RETRY_BTN_SX: SxProps<Theme> = {
  display: 'inline-flex',
  alignItems: 'center',
  gap: 0.5,
  px: 1,
  py: 0.4,
  cursor: 'pointer',
  bgcolor: 'transparent',
  color: SKETCH_BLUE,
  border: `2px solid ${SKETCH_BLUE}`,
  borderRadius: SKETCH_RADIUS,
  boxShadow: `2px 2px 0 0 ${SKETCH_BLUE}`,
  fontFamily: 'Patrick Hand',
  fontSize: '0.75rem',
  fontWeight: 700,
  transition: 'all 0.15s ease',
  '&:hover': { transform: 'rotate(-10deg) translate(-1px,-1px)', boxShadow: `3px 3px 0 0 ${SKETCH_BLUE}` },
  '&:active': { transform: 'translate(1px,1px)', boxShadow: 'none' },
};

const REMOVE_BTN_SX: SxProps<Theme> = {
  display: 'inline-flex',
  alignItems: 'center',
  cursor: 'pointer',
  p: 0.5,
  bgcolor: 'transparent',
  color: 'text.disabled',
  border: '2px solid',
  borderColor: 'divider',
  borderRadius: SKETCH_RADIUS,
  transition: 'all 0.2s ease',
  '&:hover': {
    color: '#EF4444',
    borderColor: '#EF4444',
    boxShadow: '2px 2px 0 0 #EF4444',
    transform: 'rotate(90deg)',
  },
  '&:active': { transform: 'rotate(90deg) translate(1px,1px)', boxShadow: 'none' },
};

const QueueItemComponent: React.FC<QueueItemProps> = ({ job }) => {
  const removeJob = useQueueStore((s) => s.removeJob);
  const markRetried = useQueueStore((s) => s.markRetried);
  const [isPending, setIsPending] = useState(false);
  const [errorExpanded, setErrorExpanded] = useState(false);

  const isActive     = job.status === 'downloading' || job.status === 'merging' || job.status === 'converting' || job.status === 'finalizing';
  const isMerging    = job.status === 'merging' || job.status === 'converting' || job.status === 'finalizing';
  const isDownloading= job.status === 'downloading';
  const isQueued     = job.status === 'queued';
  const isDone       = job.status === 'completed';
  const isFailed     = job.status === 'failed';
  const isCancelled  = job.status === 'cancelled';
  const isPaused     = job.status === 'paused';

  const statusColor = STATUS_COLORS[job.status] ?? '#64748B';
  const rotation    = getRotation(job.jobId);

  const withPending = useCallback(
    (action: () => Promise<void>, fallbackMsg: string) => async () => {
      if (isPending) return;
      setIsPending(true);
      try {
        await action();
      } catch (err) {
        toast.error(extractErrorMessage(err, fallbackMsg));
      } finally {
        setIsPending(false);
      }
    },
    [isPending]
  );

  const handleCancel      = withPending(() => cancelDownload(job.jobId), 'Failed to cancel download');
  const handlePause       = withPending(() => pauseDownload(job.jobId), 'Failed to pause download');
  const handleResume      = withPending(() => resumeDownload(job.jobId), 'Failed to resume download');
  const handleRetry       = withPending(async () => {
    await retryDownload(job.jobId);
    markRetried(job.jobId);
  }, 'Failed to retry download');
  const handleRemove      = withPending(async () => {
    if (IS_TAURI) {
      try {
        await removeJobCommand(job.jobId);
      } catch (err) {
        if (!extractErrorMessage(err, '').includes('Job not found')) {
          throw err;
        }
      }
    }
    removeJob(job.jobId);
  }, 'Failed to remove download');

  const handleOpenFolder  = async () => {
    if (!job.filePath) return;
    try {
      await openContainingFolder(job.filePath);
    } catch (err) {
      toast.error(extractErrorMessage(err, 'Failed to open folder'));
    }
  };

  const cardSx = useMemo<SxProps<Theme>>(
    () => [
      CARD_BASE_SX,
      {
        borderLeft: `5px solid ${statusColor}`,
        transform: `rotate(${rotation}deg)`,
        opacity: isPending ? 0.8 : 1,
      },
      ...(isActive || isQueued ? [CARD_THUMBTACK_SX] : []),
    ],
    [statusColor, rotation, isPending, isActive, isQueued]
  );

  const thumbFrameSx = useMemo<SxProps<Theme>>(
    () => [THUMB_FRAME_BASE_SX, { transform: `rotate(${-rotation * 1.5}deg)` }],
    [rotation]
  );

  const thumbImgSx = useMemo<SxProps<Theme>>(
    () => [
      THUMB_IMG_BASE_SX,
      { filter: isDone ? 'none' : isCancelled || isFailed ? 'grayscale(80%)' : 'sepia(0.15)' },
    ],
    [isDone, isCancelled, isFailed]
  );

  const titleSx = useMemo<SxProps<Theme>>(
    () => [TITLE_BASE_SX, { color: isFailed || isCancelled ? 'text.secondary' : 'text.primary' }],
    [isFailed, isCancelled]
  );

  const badgeSx = useMemo<SxProps<Theme>>(
    () => [
      STATUS_BADGE_BASE_SX,
      {
        color: statusColor,
        border: `2px solid ${statusColor}`,
        boxShadow: `2px 2px 0 0 ${statusColor}55`,
      },
    ],
    [statusColor]
  );

  const progressSx = useMemo<SxProps<Theme>>(
    () => [
      PROGRESS_BAR_BASE_SX,
      {
        '& .MuiLinearProgress-bar': {
          bgcolor: isPaused ? '#F59E0B' : isMerging ? '#8B5CF6' : 'primary.main',
          borderRadius: SKETCH_RADIUS,
        },
      },
    ],
    [isPaused, isMerging]
  );

  return (
    <Box sx={cardSx}>
      <Box display="flex" gap={2} alignItems="flex-start">
        {/* Thumbnail — Polaroid style */}
        {job.thumbnail && (
          <Box sx={thumbFrameSx}>
            <Box
              component="img"
              src={job.thumbnail}
              alt={job.title}
              sx={thumbImgSx}
            />
          </Box>
        )}

        {/* Content */}
        <Box flex={1} minWidth={0} pt={0.25}>
          {/* Title row */}
          <Box display="flex" alignItems="flex-start" justifyContent="space-between" gap={1} mb={0.75}>
            <Typography variant="h6" sx={titleSx}>
              {truncate(job.title, 55)}
            </Typography>

            {/* Status badge — custom Box so borderRadius isn't overridden by MUI Chip internals */}
            <Box sx={badgeSx}>
              {STATUS_LABELS[job.status] ?? job.status}
            </Box>
          </Box>

          {/* Meta — written like pencil annotations */}
          <Box display="flex" gap={1.5} mb={1} flexWrap="wrap">
            <Typography variant="caption" color="text.secondary" sx={META_CAPTION_SX}>
              {job.audioOnly
                ? `🎵 ${(job.format || 'mp3').toUpperCase()}`
                : `📹 ${job.quality} ${(job.format || 'mp4').toUpperCase()}`}
            </Typography>
            {job.uploader && (
              <Typography variant="caption" color="text.secondary" sx={META_CAPTION_SX}>
                · {job.uploader}
              </Typography>
            )}
            {job.duration && (
              <Typography variant="caption" color="text.secondary" sx={META_CAPTION_SX}>
                · {formatDuration(job.duration)}
              </Typography>
            )}
          </Box>

          {/* Progress bar — marker-streak style */}
          {(isActive || isQueued || isPaused) && (
            <Box>
              <LinearProgress
                variant={isQueued || isMerging ? 'indeterminate' : 'determinate'}
                value={isQueued || isMerging ? undefined : job.progress}
                sx={progressSx}
              />
              {(isActive || isPaused) && (
                <Box display="flex" justifyContent="space-between" mt={0.5}>
                  <Typography variant="caption" color="text.secondary" sx={PROGRESS_CAPTION_SX}>
                    {isMerging
                      ? (POSTPROCESS_STAGE_LABELS[job.status] ?? '⚙️ Processing…')
                      : isPaused
                      ? `⏸️ Paused at ${Math.round(job.progress)}%${job.totalSize ? ` of ${job.totalSize}` : ''}`
                      : `${Math.round(job.progress)}%${job.totalSize ? ` of ${job.totalSize}` : ''}${job.speed ? ` · ${formatSpeed(job.speed)}` : ''}`}
                  </Typography>
                  {!isMerging && !isPaused && job.eta && (
                    <Typography variant="caption" color="text.secondary" sx={PROGRESS_CAPTION_SX}>
                      ETA {job.eta}
                    </Typography>
                  )}
                </Box>
              )}
            </Box>
          )}

          {/* Error message with expandable full output + copy */}
          {isFailed && job.error && (
            <Box mt={0.5}>
              <Typography variant="caption" sx={ERROR_TEXT_SX}>
                ⚠️ {errorExpanded || job.error.length <= 80 ? job.error : truncate(job.error, 80)}
              </Typography>
              <Box display="flex" gap={0.75} mt={0.5} flexWrap="wrap">
                {job.error.length > 80 && (
                  <Box
                    component="button"
                    type="button"
                    onClick={() => setErrorExpanded((v) => !v)}
                    sx={ERROR_ACTION_BTN_SX}
                  >
                    {errorExpanded ? 'Hide details' : 'Show details'}
                  </Box>
                )}
                <Box
                  component="button"
                  type="button"
                  onClick={async () => {
                    try {
                      await navigator.clipboard.writeText(job.error!);
                      toast.success('Error copied');
                    } catch {
                      toast.error('Could not copy error');
                    }
                  }}
                  aria-label="Copy error"
                  sx={ERROR_ACTION_BTN_SX}
                >
                  <CopyIcon sx={{ fontSize: 12 }} />
                  Copy
                </Box>
              </Box>
            </Box>
          )}
        </Box>

        {/* Action buttons — sketch mini-button style */}
        <Box display="flex" flexDirection="column" gap={0.75} alignItems="center" flexShrink={0} pt={0.5}>
          {isPending && (
            <CircularProgress size={18} thickness={4} sx={SPINNER_SX} />
          )}

          {/* Open folder — sketch stamp button */}
          {isDone && job.filePath && !isPending && (
            <Tooltip title="Open folder">
              <Box component="button" type="button" onClick={handleOpenFolder} sx={OPEN_BTN_SX}>
                <FolderOpen sx={ICON_SM_SX} />
                Open
              </Box>
            </Tooltip>
          )}

          {/* Pause / Cancel — active downloads */}
          {(isActive || isQueued) && !isPending && (
            <Box display="flex" flexDirection="column" gap={0.5} alignItems="center">
              {isDownloading && (
                <Tooltip title="Pause">
                  <Box component="button" type="button" onClick={handlePause} sx={PAUSE_BTN_SX}>
                    <PauseIcon sx={ICON_SM_SX} />
                  </Box>
                </Tooltip>
              )}
              {isMerging && (
                <Tooltip title="Merging — cannot pause">
                  <Box sx={MERGING_PAUSE_BOX_SX}>
                    <PauseIcon sx={ICON_SM_SX} />
                  </Box>
                </Tooltip>
              )}
              <Tooltip title="Cancel">
                <Box component="button" type="button" onClick={handleCancel} sx={CANCEL_BTN_SX}>
                  <CancelIcon sx={ICON_SM_SX} />
                </Box>
              </Tooltip>
            </Box>
          )}

          {/* Resume / Cancel — paused */}
          {isPaused && !isPending && (
            <Box display="flex" flexDirection="column" gap={0.5} alignItems="center">
              <Tooltip title="Resume">
                <Box component="button" type="button" onClick={handleResume} sx={RESUME_BTN_SX}>
                  <ResumeIcon sx={ICON_SM_SX} />
                </Box>
              </Tooltip>
              <Tooltip title="Cancel">
                <Box component="button" type="button" onClick={handleCancel} sx={CANCEL_BTN_SX}>
                  <CancelIcon sx={ICON_SM_SX} />
                </Box>
              </Tooltip>
            </Box>
          )}

          {/* Retry — failed or cancelled */}
          {(isFailed || isCancelled) && !isPending && (
            <Tooltip title="Retry download">
              <Box component="button" type="button" onClick={handleRetry} sx={RETRY_BTN_SX}>
                <RetryIcon sx={ICON_SM_SX} />
                Retry
              </Box>
            </Tooltip>
          )}

          {/* Remove from list — done/failed/cancelled */}
          {(isCancelled || isFailed || isDone) && !isPending && (
            <Tooltip title="Remove from list">
              <Box component="button" type="button" onClick={handleRemove} sx={REMOVE_BTN_SX}>
                <CancelIcon sx={ICON_SM_SX} />
              </Box>
            </Tooltip>
          )}
        </Box>
      </Box>
    </Box>
  );
};

const QueueItem = React.memo(QueueItemComponent);
QueueItem.displayName = 'QueueItem';

export default QueueItem;
