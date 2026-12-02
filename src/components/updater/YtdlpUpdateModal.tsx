import { useCallback, useEffect, useRef, useState } from 'react';
import {
  Box,
  Typography,
  LinearProgress,
  CircularProgress,
  Dialog,
  DialogContent,
} from '@mui/material';
import CheckCircleIcon from '@mui/icons-material/CheckCircle';
import ErrorIcon from '@mui/icons-material/Error';
import { onSetupProgress, type SetupProgress, type UnlistenFn } from '../../services/tauriApi';
import { updateYtdlp, type YtdlpUpdateInfo } from '../../services/updaterService';
import { extractErrorMessage } from '../../utils/errors';
import { SKETCH_RADIUS } from '../../utils/sketchStyles';

type Phase = 'downloading' | 'complete' | 'error';

interface Props {
  ytdlpUpdate: YtdlpUpdateInfo;
  onDone: () => void;
}

/**
 * Progress modal for the yt-dlp re-download. Listens to the existing
 * `setup://progress` stream (name = "yt-dlp"), drives a progress bar, then
 * auto-closes on success. On failure it surfaces a Retry button.
 */
export function YtdlpUpdateModal({ ytdlpUpdate, onDone }: Props) {
  const [phase, setPhase] = useState<Phase>('downloading');
  const [progress, setProgress] = useState(0);
  const [message, setMessage] = useState('Starting…');
  const [error, setError] = useState<string | null>(null);
  const onDoneRef = useRef(onDone);
  onDoneRef.current = onDone;

  const mountedRef = useRef(true);
  const inFlightRef = useRef(false);
  const unlistenRef = useRef<UnlistenFn | null>(null);

  const run = useCallback(async () => {
    if (inFlightRef.current) return;
    inFlightRef.current = true;

    let sawProgressError = false;
    if (mountedRef.current) {
      setPhase('downloading');
      setProgress(0);
      setMessage('Starting…');
      setError(null);
    }

    try {
      const unlisten = await onSetupProgress((p: SetupProgress) => {
        if (!mountedRef.current || p.name !== 'yt-dlp') return;
        if (p.status === 'error') {
          sawProgressError = true;
          setPhase('error');
          setError(p.message);
          return;
        }
        if (sawProgressError) return;
        setProgress(p.progress);
        setMessage(p.message);
      });

      if (!mountedRef.current) {
        unlisten();
        return;
      }
      unlistenRef.current?.();
      unlistenRef.current = unlisten;

      await updateYtdlp();
      if (!mountedRef.current || sawProgressError) return;

      setPhase('complete');
      setProgress(100);
      setMessage('yt-dlp updated successfully!');
    } catch (e) {
      if (!mountedRef.current) return;
      sawProgressError = true;
      setPhase('error');
      setError(extractErrorMessage(e, 'Failed to update yt-dlp'));
    } finally {
      inFlightRef.current = false;
      unlistenRef.current?.();
      unlistenRef.current = null;
    }
  }, []);

  // Kick off the download once on mount (guarded against React StrictMode double-invoke).
  useEffect(() => {
    mountedRef.current = true;
    void run();
    return () => {
      mountedRef.current = false;
      unlistenRef.current?.();
      unlistenRef.current = null;
    };
  }, [run]);

  // Auto-close 2s after a successful update.
  useEffect(() => {
    if (phase !== 'complete') return;
    const timer = setTimeout(() => onDoneRef.current(), 2000);
    return () => clearTimeout(timer);
  }, [phase]);

  const sketchButton = (color: string, filled = false) => ({
    px: 2,
    py: 0.75,
    cursor: 'pointer',
    fontFamily: '"Patrick Hand", cursive',
    fontWeight: 700,
    fontSize: '0.95rem',
    color: filled ? '#fff' : color,
    bgcolor: filled ? color : 'transparent',
    border: `2px solid ${color}`,
    borderRadius: SKETCH_RADIUS,
    transition: 'transform 0.15s ease',
    '&:hover': { transform: 'translateY(-1px) rotate(-0.5deg)' },
    '&:active': { transform: 'translateY(1px)' },
  });

  const barColor = phase === 'error' ? '#EF4444' : phase === 'complete' ? '#10B981' : 'primary.main';

  const canDismiss = phase === 'error' || phase === 'complete';

  return (
    <Dialog
      open
      disableEscapeKeyDown={!canDismiss}
      onClose={() => {
        if (canDismiss) onDoneRef.current();
      }}
      aria-labelledby="ytdlp-update-dialog-title"
      maxWidth="xs"
      fullWidth
      PaperProps={{
        sx: {
          p: 1,
          bgcolor: 'background.paper',
          border: '2px solid',
          borderColor: 'text.primary',
          borderRadius: SKETCH_RADIUS,
          boxShadow: '6px 6px 0 0 rgba(45,45,45,0.85)',
          '.dark-mode &': { boxShadow: '6px 6px 0 0 rgba(0,0,0,0.85)' },
          transform: 'rotate(-0.5deg)',
        },
      }}
    >
      <DialogContent sx={{ p: 2.5 }}>
        {/* Header */}
        <Box sx={{ display: 'flex', alignItems: 'center', gap: 1, mb: 2 }}>
          {phase === 'complete' && <CheckCircleIcon sx={{ color: '#10B981', fontSize: 24 }} />}
          {phase === 'error' && <ErrorIcon sx={{ color: '#EF4444', fontSize: 24 }} />}
          {phase === 'downloading' && <CircularProgress size={18} sx={{ color: 'primary.main' }} />}
          <Typography
            id="ytdlp-update-dialog-title"
            component="h2"
            sx={{ fontFamily: 'Kalam', fontWeight: 700, fontSize: '1.3rem' }}
          >
            {phase === 'complete' ? 'yt-dlp updated' : phase === 'error' ? 'Update failed' : 'Updating yt-dlp'}
          </Typography>
        </Box>

        {/* Version transition */}
        <Typography
          sx={{ fontFamily: 'Patrick Hand', fontSize: '1.05rem', color: 'text.secondary', mb: 2 }}
        >
          {ytdlpUpdate.currentVersion} &nbsp;→&nbsp; {ytdlpUpdate.latestVersion}
        </Typography>

        {/* Progress bar (hidden once errored) */}
        {phase !== 'error' && (
          <Box sx={{ mb: 1 }}>
            <LinearProgress
              variant="determinate"
              value={progress}
              sx={{
                height: 10,
                borderRadius: SKETCH_RADIUS,
                border: '1.5px solid',
                borderColor: 'text.primary',
                bgcolor: 'rgba(0,0,0,0.06)',
                '.dark-mode &': { bgcolor: 'rgba(255,255,255,0.06)' },
                '& .MuiLinearProgress-bar': { bgcolor: barColor, borderRadius: SKETCH_RADIUS },
              }}
            />
            <Typography
              sx={{ mt: 0.75, fontFamily: 'Patrick Hand', fontSize: '0.9rem', color: 'text.secondary' }}
            >
              {Math.round(progress)}% &nbsp;·&nbsp; {message}
            </Typography>
          </Box>
        )}

        {/* Error message */}
        {phase === 'error' && error && (
          <Typography
            sx={{ fontFamily: 'Patrick Hand', fontSize: '0.9rem', color: '#EF4444', mb: 1, lineHeight: 1.4 }}
          >
            ⚠️ {error}
          </Typography>
        )}

        {/* Actions */}
        <Box sx={{ display: 'flex', justifyContent: 'flex-end', gap: 1, mt: 2 }}>
          {phase === 'error' && (
            <>
              <Box component="button" type="button" onClick={onDone} sx={sketchButton('#6B7280')}>
                Close
              </Box>
              <Box
                component="button"
                type="button"
                className="sketch-button"
                onClick={run}
                sx={{ fontSize: '0.95rem', px: 2, py: 0.75 }}
              >
                Retry
              </Box>
            </>
          )}
        </Box>
      </DialogContent>
    </Dialog>
  );
}
