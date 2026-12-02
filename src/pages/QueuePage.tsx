import React, { useMemo, useRef, useState } from 'react';
import { Box, Chip, Container, Typography } from '@mui/material';
import { useVirtualizer } from '@tanstack/react-virtual';
import { measureNonZeroElement, observeNonZeroRect } from '../utils/virtualizer';
import {
  DeleteSweep as ClearIcon,
  Pause as PauseIcon,
  PlayArrow as ResumeIcon,
  Replay as RetryIcon,
  WarningAmber as WarningAmberIcon,
} from '@mui/icons-material';
import { useQueueStore } from '../store/queueStore';
import QueueItem from '../components/queue/QueueItem';
import { ErrorBoundary } from '../components/ErrorBoundary';
import {
  clearFinished,
  IS_TAURI,
  pauseDownload,
  resumeDownload,
  retryDownload,
} from '../services/tauriApi';
import { extractErrorMessage } from '../utils/errors';
import { SKETCH_RADIUS } from '../utils/sketchStyles';
import type { DownloadJob, DownloadStatus } from '../types/download';
import toast from 'react-hot-toast';

const VIRTUALIZE_THRESHOLD = 50;

type QueueFilter = 'all' | 'active' | 'paused' | 'failed' | 'done';

const ACTIVE_OR_QUEUED = new Set<DownloadStatus>([
  'queued',
  'downloading',
  'merging',
  'converting',
  'finalizing',
]);
const DONE_OR_CANCELLED = new Set<DownloadStatus>(['completed', 'cancelled']);

const FILTER_LABELS: { key: QueueFilter; label: string }[] = [
  { key: 'all', label: 'All' },
  { key: 'active', label: 'Active' },
  { key: 'paused', label: 'Paused' },
  { key: 'failed', label: 'Failed' },
  { key: 'done', label: 'Done' },
];

const BATCH_BTN_SX = {
  display: 'inline-flex',
  alignItems: 'center',
  gap: 0.5,
  px: 1.5,
  py: 0.6,
  cursor: 'pointer',
  bgcolor: 'transparent',
  color: 'text.primary',
  border: '2px solid',
  borderColor: 'text.primary',
  borderRadius: SKETCH_RADIUS,
  boxShadow: '2px 2px 0 0 rgba(45,45,45,0.75)',
  fontFamily: 'Patrick Hand',
  fontSize: '0.9rem',
  fontWeight: 700,
  '&:hover': { transform: 'translate(-1px, -1px)', borderColor: 'primary.main', color: 'primary.main' },
  '&:disabled': { opacity: 0.5, cursor: 'not-allowed', transform: 'none' },
};

const QueuePage: React.FC = () => {
  const jobs = useQueueStore((s) => s.jobs);
  const clearCompleted = useQueueStore((s) => s.clearCompleted);
  const markRetried = useQueueStore((s) => s.markRetried);
  const activeCount = useQueueStore((s) => s.activeCount);

  const [filter, setFilter] = useState<QueueFilter>('all');
  const [batchPending, setBatchPending] = useState(false);

  const counts = useMemo(() => {
    let active = 0;
    let pausable = 0;
    let paused = 0;
    let failed = 0;
    let done = 0;
    let queued = 0;
    for (const j of jobs) {
      if (ACTIVE_OR_QUEUED.has(j.status)) active++;
      if (j.status === 'queued') queued++;
      if (j.status === 'queued' || j.status === 'downloading') pausable++;
      if (j.status === 'paused') paused++;
      if (j.status === 'failed') failed++;
      if (DONE_OR_CANCELLED.has(j.status)) done++;
    }
    return { all: jobs.length, active, pausable, paused, failed, done, queued };
  }, [jobs]);

  const filteredJobs = useMemo(() => {
    switch (filter) {
      case 'active':
        return jobs.filter((j) => ACTIVE_OR_QUEUED.has(j.status));
      case 'paused':
        return jobs.filter((j) => j.status === 'paused');
      case 'failed':
        return jobs.filter((j) => j.status === 'failed');
      case 'done':
        return jobs.filter((j) => DONE_OR_CANCELLED.has(j.status));
      default:
        return jobs;
    }
  }, [jobs, filter]);

  const listParentRef = useRef<HTMLDivElement>(null);
  const shouldVirtualize = filteredJobs.length > VIRTUALIZE_THRESHOLD;

  const rowVirtualizer = useVirtualizer({
    count: shouldVirtualize ? filteredJobs.length : 0,
    getScrollElement: () => listParentRef.current,
    estimateSize: () => 132,
    gap: 12,
    overscan: 6,
    initialRect: { width: 800, height: 600 },
    observeElementRect: observeNonZeroRect,
    measureElement: measureNonZeroElement,
  });

  const renderQueueRow = (job: DownloadJob) => (
    <ErrorBoundary
      fallback={
        <Box
          sx={{
            // Sketch card shell — matches QueueItem, red error accent
            bgcolor: 'background.paper',
            borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
            border: '2px solid #ff4d4d',
            borderLeft: '5px solid #ff4d4d',
            boxShadow: '4px 4px 0 0 rgba(255,77,77,0.4)',
            transform: 'rotate(-0.6deg)',
            p: 2,
            display: 'flex',
            alignItems: 'center',
            gap: 1.5,
            fontFamily: 'Patrick Hand',
          }}
        >
          <WarningAmberIcon sx={{ color: '#ff4d4d', fontSize: 28, flexShrink: 0 }} />
          <Box minWidth={0}>
            <Typography sx={{ fontFamily: 'Kalam', fontWeight: 700, color: '#ff4d4d', fontSize: '1.05rem', lineHeight: 1.2 }}>
              Couldn't show this download
            </Typography>
            <Typography sx={{ fontFamily: 'Patrick Hand', color: 'text.secondary', fontSize: '0.95rem' }}>
              Try "Clear finished" or reload the app.
            </Typography>
          </Box>
        </Box>
      }
    >
      <QueueItem job={job} />
    </ErrorBoundary>
  );

  const hasCompleted = counts.failed > 0 || counts.done > 0;

  const runBatchAction = async (
    targetJobs: DownloadJob[],
    action: (jobId: string) => Promise<void>,
    errorLabel: string
  ) => {
    if (batchPending || targetJobs.length === 0) return;
    setBatchPending(true);
    try {
      const results = await Promise.allSettled(targetJobs.map((j) => action(j.jobId)));
      const failures = results.filter((r) => r.status === 'rejected').length;
      if (failures > 0) {
        toast.error(`${errorLabel} (${failures} failed)`);
      }
    } finally {
      setBatchPending(false);
    }
  };

  const handlePauseAll = () =>
    runBatchAction(
      jobs.filter((j) => j.status === 'queued' || j.status === 'downloading'),
      pauseDownload,
      'Failed to pause some downloads'
    );

  const handleResumeAll = () =>
    runBatchAction(
      jobs.filter((j) => j.status === 'paused'),
      resumeDownload,
      'Failed to resume some downloads'
    );

  const handleRetryAllFailed = () =>
    runBatchAction(
      jobs.filter((j) => j.status === 'failed'),
      async (jobId) => {
        await retryDownload(jobId);
        markRetried(jobId);
      },
      'Failed to retry some downloads'
    );

  const handleClearFinished = async () => {
    if (batchPending) return;
    setBatchPending(true);
    try {
      if (IS_TAURI) {
        await clearFinished();
      }
      clearCompleted();
    } catch (err) {
      toast.error(extractErrorMessage(err, 'Failed to clear finished downloads'));
    } finally {
      setBatchPending(false);
    }
  };

  const subtitleText = useMemo(() => {
    if (jobs.length === 0) return 'No downloads yet';
    if (activeCount > 0) {
      return `${activeCount} download${activeCount > 1 ? 's' : ''} in progress${
        counts.paused > 0 ? ` · ${counts.paused} paused` : ''
      }`;
    }
    const parts: string[] = [];
    if (counts.queued > 0) parts.push(`${counts.queued} queued`);
    if (counts.paused > 0) parts.push(`${counts.paused} paused`);
    if (counts.failed > 0) parts.push(`${counts.failed} failed`);
    if (parts.length > 0) return parts.join(' · ');
    return 'All downloads finished';
  }, [jobs.length, activeCount, counts.queued, counts.paused, counts.failed]);

  return (
    <Container maxWidth="md" sx={{ py: 5 }}>
      {/* Header */}
      <Box display="flex" alignItems="flex-start" justifyContent="space-between" gap={2} mb={3} flexWrap="wrap">
        <Box>
          <Typography variant="h4" fontWeight={800} color="primary" letterSpacing="-0.02em" sx={{ fontFamily: 'Kalam', transform: 'rotate(-2deg)' }}>
            Download Queue
          </Typography>
          <Typography variant="body2" color="text.secondary" mt={0.5} sx={{ fontFamily: 'Patrick Hand', fontSize: '0.95rem' }}>
            {subtitleText}
          </Typography>
        </Box>

        {jobs.length > 0 && (
          <Box display="flex" alignItems="center" gap={1} flexWrap="wrap">
            {counts.pausable > 0 && (
              <Box component="button" type="button" onClick={handlePauseAll} disabled={batchPending} sx={BATCH_BTN_SX}>
                <PauseIcon sx={{ fontSize: 15 }} />
                Pause all
              </Box>
            )}
            {counts.paused > 0 && (
              <Box component="button" type="button" onClick={handleResumeAll} disabled={batchPending} sx={BATCH_BTN_SX}>
                <ResumeIcon sx={{ fontSize: 15 }} />
                Resume all
              </Box>
            )}
            {counts.failed > 0 && (
              <Box component="button" type="button" onClick={handleRetryAllFailed} disabled={batchPending} sx={BATCH_BTN_SX}>
                <RetryIcon sx={{ fontSize: 15 }} />
                Retry all failed
              </Box>
            )}
            {hasCompleted && (
              <Box
                component="button"
                type="button"
                className="sketch-button"
                onClick={handleClearFinished}
                disabled={batchPending}
                sx={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 0.75,
                  px: 2,
                  py: 0.65,
                  fontSize: '0.95rem',
                }}
              >
                <ClearIcon sx={{ fontSize: 16 }} />
                Clear finished
              </Box>
            )}
          </Box>
        )}
      </Box>

      {/* Status filter bar */}
      {jobs.length > 0 && (
        <Box display="flex" gap={1} mb={3} flexWrap="wrap" role="tablist" aria-label="Queue status filter">
          {FILTER_LABELS.map(({ key, label }) => {
            const count = counts[key];
            const selected = filter === key;
            return (
              <Chip
                key={key}
                label={`${label} (${count})`}
                onClick={() => setFilter(key)}
                size="small"
                sx={{
                  fontFamily: 'Patrick Hand',
                  fontSize: '0.9rem',
                  fontWeight: 700,
                  border: '2px solid',
                  borderColor: selected ? 'primary.main' : 'text.primary',
                  bgcolor: selected ? 'primary.main' : 'transparent',
                  color: selected ? '#fff' : 'text.primary',
                  borderRadius: SKETCH_RADIUS,
                  '&:hover': {
                    bgcolor: selected ? 'primary.main' : 'rgba(0,0,0,0.05)',
                  },
                }}
              />
            );
          })}
        </Box>
      )}

      {/* Queue list */}
      {jobs.length === 0 ? (
        <Box
          sx={{
            textAlign: 'center',
            py: 12,
            color: 'text.primary',
            border: '2px dashed',
            borderColor: 'text.primary',
            borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
            fontFamily: 'Patrick Hand',
          }}
        >
          <Typography variant="h2" sx={{ mb: 2, opacity: 0.8, color: 'primary.main', fontFamily: 'Kalam' }}>⬇</Typography>
          <Typography variant="h6" fontWeight={600} color="text.primary" mb={1} sx={{ fontFamily: 'Patrick Hand' }}>
            Your queue is empty
          </Typography>
          <Typography variant="body2" color="text.secondary">
            Head to the Download page and add a video to get started.
          </Typography>
        </Box>
      ) : filteredJobs.length === 0 ? (
        <Box
          sx={{
            textAlign: 'center',
            py: 8,
            color: 'text.secondary',
            border: '2px dashed',
            borderColor: 'text.primary',
            borderRadius: SKETCH_RADIUS,
            fontFamily: 'Patrick Hand',
          }}
        >
          <Typography variant="h6" color="text.primary" mb={1} sx={{ fontFamily: 'Patrick Hand' }}>
            No {filter} downloads
          </Typography>
          <Box component="button" type="button" onClick={() => setFilter('all')} sx={BATCH_BTN_SX}>
            Show all ({counts.all})
          </Box>
        </Box>
      ) : shouldVirtualize ? (
        <Box
          ref={listParentRef}
          sx={{
            maxHeight: '65vh',
            overflowY: 'auto',
            pr: 0.5,
          }}
        >
          <Box sx={{ height: `${rowVirtualizer.getTotalSize()}px`, width: '100%', position: 'relative' }}>
            {rowVirtualizer.getVirtualItems().map((virtualRow) => {
              const job = filteredJobs[virtualRow.index];
              if (!job) return null;
              return (
                <Box
                  key={job.jobId}
                  ref={rowVirtualizer.measureElement}
                  data-index={virtualRow.index}
                  sx={{
                    position: 'absolute',
                    top: 0,
                    left: 0,
                    width: '100%',
                    transform: `translateY(${virtualRow.start}px)`,
                  }}
                >
                  {renderQueueRow(job)}
                </Box>
              );
            })}
          </Box>
        </Box>
      ) : (
        <Box display="flex" flexDirection="column" gap={1.5}>
          {filteredJobs.map((job) => (
            <Box key={job.jobId} className="sketch-reveal">
              {renderQueueRow(job)}
            </Box>
          ))}
        </Box>
      )}
    </Container>
  );
};

export default QueuePage;
