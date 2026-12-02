import { create } from 'zustand';
import { immer } from 'zustand/middleware/immer';
import type {
  DownloadJob,
  DownloadStatus,
  ProgressPayload,
  QueueState,
  QueuePatch,
} from '../types/download';

/**
 * Status priority used to reconcile stale queue://updated patches against more
 * recent optimistic updates. A patch may only move a job to a status of equal
 * or higher priority — a lower-priority status is treated as a stale event and
 * ignored (e.g. a late `downloading` patch must not clobber `markPaused`).
 *
 *   terminal (completed/failed/cancelled) > paused > active > queued
 */
const STATUS_RANK: Record<DownloadStatus, number> = {
  queued: 0,
  downloading: 1,
  merging: 1,
  converting: 1,
  finalizing: 1,
  paused: 2,
  completed: 3,
  failed: 3,
  cancelled: 3,
};

const ACTIVE_STATUSES = new Set<DownloadStatus>([
  'downloading',
  'merging',
  'converting',
  'finalizing',
]);

/** Rank shared by the terminal statuses (completed/failed/cancelled). */
const TERMINAL_RANK = 3;
const PENDING_EVENT_TTL_MS = 60_000;

interface BufferedEventPatch {
  status?: DownloadStatus;
  progress?: number;
  totalSize?: string;
  speed?: string;
  eta?: string;
  error?: string | null;
  filePath?: string;
  completedAt?: number;
  receivedAt: number;
}

function countActiveJobs(jobs: DownloadJob[]): number {
  let count = 0;
  for (const job of jobs) {
    if (ACTIVE_STATUSES.has(job.status)) {
      count += 1;
    }
  }
  return count;
}

function canApplyRankedStatus(
  currentStatus: DownloadStatus,
  incomingStatus: DownloadStatus
): boolean {
  const existingRank = STATUS_RANK[currentStatus];
  const incomingRank = STATUS_RANK[incomingStatus];
  const existingIsTerminal = existingRank === TERMINAL_RANK;
  return !(
    incomingRank < existingRank ||
    (existingIsTerminal && incomingStatus !== currentStatus)
  );
}

function isProgressBlocked(status: DownloadStatus): boolean {
  return (
    status === 'paused' ||
    status === 'cancelled' ||
    status === 'completed' ||
    status === 'failed'
  );
}

function sweepStalePendingEvents(
  pending: Record<string, BufferedEventPatch>,
  now: number
) {
  for (const [id, entry] of Object.entries(pending)) {
    if (now - entry.receivedAt > PENDING_EVENT_TTL_MS) {
      delete pending[id];
    }
  }
}

function bufferEarlyPatch(
  pending: Record<string, BufferedEventPatch>,
  jobId: string,
  incoming: Omit<BufferedEventPatch, 'receivedAt'>,
  forceReset = false
) {
  const now = Date.now();
  const prev = pending[jobId];
  if (!prev) {
    pending[jobId] = { ...incoming, receivedAt: now };
    return;
  }

  if (
    !forceReset &&
    prev.status &&
    incoming.status &&
    !canApplyRankedStatus(prev.status, incoming.status)
  ) {
    return;
  }

  pending[jobId] = {
    ...prev,
    ...incoming,
    receivedAt: now,
  };
}

interface QueueStore {
  jobs: DownloadJob[];
  activeCount: number;
  maxConcurrent: number;
  pendingEvents: Record<string, BufferedEventPatch>;

  // Actions
  addJob: (job: DownloadJob) => void;
  updateProgress: (payload: ProgressPayload) => void;
  markComplete: (jobId: string, filePath: string) => void;
  markError: (jobId: string, error: string) => void;
  markCancelled: (jobId: string) => void;
  markPaused: (jobId: string) => void;
  markResumed: (jobId: string) => void;
  markRetried: (jobId: string) => void;
  removeJob: (jobId: string) => void;
  /**
   * Called on initial load / page focus via `getQueue()` invoke.
   * Receives full DownloadJob objects — adds new jobs, does NOT overwrite existing
   * ones to avoid clobbering frontend-only fields (thumbnail, subtitleOptions).
   */
  setQueueState: (state: QueueState) => void;
  /**
   * Called on `queue://updated` events from the Rust backend.
   * Receives compact QueueJobPatch objects (status, progress, speed, eta, error only).
   * Safely merges into existing jobs without touching fields the backend doesn't own.
   */
  applyQueuePatch: (patch: QueuePatch) => void;
  clearCompleted: () => void;
}

export const useQueueStore = create<QueueStore>()(
  immer((set) => ({
    jobs: [],
    activeCount: 0,
    maxConcurrent: 2,
    pendingEvents: {},

    addJob: (job) =>
      set((state) => {
        const now = Date.now();
        sweepStalePendingEvents(state.pendingEvents, now);

        const buffered = state.pendingEvents[job.jobId];
        if (buffered) {
          if (buffered.status !== undefined) job.status = buffered.status;
          if (buffered.progress !== undefined) job.progress = buffered.progress;
          if (buffered.totalSize !== undefined) job.totalSize = buffered.totalSize;
          if (buffered.speed !== undefined) job.speed = buffered.speed;
          if (buffered.eta !== undefined) job.eta = buffered.eta;
          if (buffered.error !== undefined) job.error = buffered.error ?? undefined;
          if (buffered.filePath !== undefined) job.filePath = buffered.filePath;
          if (buffered.completedAt !== undefined) job.completedAt = buffered.completedAt;
          delete state.pendingEvents[job.jobId];
        }

        const existingIdx = state.jobs.findIndex((j) => j.jobId === job.jobId);
        if (existingIdx === -1) {
          state.jobs.unshift(job);
        }
        state.activeCount = countActiveJobs(state.jobs);
      }),

    updateProgress: (payload) =>
      set((state) => {
        const job = state.jobs.find((j) => j.jobId === payload.jobId);
        if (job) {
          if (isProgressBlocked(job.status)) return;
          job.progress = payload.progress;
          if (payload.totalSize) {
            job.totalSize = payload.totalSize;
          }
          job.speed = payload.speed;
          job.eta = payload.eta;
          job.status = payload.status;
          state.activeCount = countActiveJobs(state.jobs);
          return;
        }
        const prev = state.pendingEvents[payload.jobId];
        if (prev?.status && isProgressBlocked(prev.status)) return;
        bufferEarlyPatch(state.pendingEvents, payload.jobId, {
          progress: payload.progress,
          ...(payload.totalSize ? { totalSize: payload.totalSize } : {}),
          speed: payload.speed,
          eta: payload.eta,
          status: payload.status,
        });
      }),

    markComplete: (jobId, filePath) =>
      set((state) => {
        const completedAt = Date.now();
        const job = state.jobs.find((j) => j.jobId === jobId);
        if (job) {
          job.status = 'completed';
          job.progress = 100;
          job.filePath = filePath;
          job.completedAt = completedAt;
          job.speed = '';
          job.eta = '';
          state.activeCount = countActiveJobs(state.jobs);
          return;
        }
        bufferEarlyPatch(state.pendingEvents, jobId, {
          status: 'completed',
          progress: 100,
          filePath,
          completedAt,
          speed: '',
          eta: '',
        });
      }),

    markError: (jobId, error) =>
      set((state) => {
        const job = state.jobs.find((j) => j.jobId === jobId);
        if (job) {
          job.status = 'failed';
          job.error = error;
          job.speed = '';
          job.eta = '';
          state.activeCount = countActiveJobs(state.jobs);
          return;
        }
        bufferEarlyPatch(state.pendingEvents, jobId, {
          status: 'failed',
          error,
          speed: '',
          eta: '',
        });
      }),

    markCancelled: (jobId) =>
      set((state) => {
        const job = state.jobs.find((j) => j.jobId === jobId);
        if (job) {
          job.status = 'cancelled';
          job.progress = 0;
          job.speed = '';
          job.eta = '';
          state.activeCount = countActiveJobs(state.jobs);
          return;
        }
        bufferEarlyPatch(state.pendingEvents, jobId, {
          status: 'cancelled',
          progress: 0,
          speed: '',
          eta: '',
        });
      }),

    markPaused: (jobId) =>
      set((state) => {
        const job = state.jobs.find((j) => j.jobId === jobId);
        if (job) {
          job.status = 'paused';
          job.speed = '';
          job.eta = '';
          state.activeCount = countActiveJobs(state.jobs);
          return;
        }
        bufferEarlyPatch(state.pendingEvents, jobId, {
          status: 'paused',
          speed: '',
          eta: '',
        });
      }),

    markResumed: (jobId) =>
      set((state) => {
        const job = state.jobs.find((j) => j.jobId === jobId);
        if (job) {
          job.status = 'queued';
          job.progress = 0;
          job.totalSize = undefined;
          job.speed = '';
          job.eta = '';
          job.error = undefined;
          state.activeCount = countActiveJobs(state.jobs);
          return;
        }
        bufferEarlyPatch(
          state.pendingEvents,
          jobId,
          {
            status: 'queued',
            progress: 0,
            speed: '',
            eta: '',
            error: null,
          },
          true
        );
      }),

    markRetried: (jobId) =>
      set((state) => {
        const job = state.jobs.find((j) => j.jobId === jobId);
        if (job) {
          if (job.status === 'failed' || job.status === 'cancelled') {
            job.status = 'queued';
            job.progress = 0;
            job.totalSize = undefined;
            job.speed = '';
            job.eta = '';
            job.error = undefined;
            state.activeCount = countActiveJobs(state.jobs);
          }
          return;
        }
        bufferEarlyPatch(
          state.pendingEvents,
          jobId,
          {
            status: 'queued',
            progress: 0,
            speed: '',
            eta: '',
            error: null,
          },
          true
        );
      }),

    removeJob: (jobId) =>
      set((state) => {
        state.jobs = state.jobs.filter((j) => j.jobId !== jobId);
        delete state.pendingEvents[jobId];
        state.activeCount = countActiveJobs(state.jobs);
      }),

    // Called via `getQueue()` invoke on initial load — receives full DownloadJob objects.
    // Only ADDS jobs not already in the store to avoid overwriting local UI state.
    setQueueState: (queueState) =>
      set((state) => {
        state.maxConcurrent = queueState.maxConcurrent;
        for (const incoming of queueState.jobs) {
          delete state.pendingEvents[incoming.jobId];
          const exists = state.jobs.some((j) => j.jobId === incoming.jobId);
          if (!exists) {
            state.jobs.push(incoming);
          }
        }
        state.activeCount =
          state.jobs.length > 0 ? countActiveJobs(state.jobs) : queueState.activeCount;
      }),

    // Called on `queue://updated` Tauri events — receives compact QueueJobPatch objects.
    // Safely updates ONLY the status fields the backend owns; never touches
    // frontend-only fields (thumbnail, title, subtitleOptions, etc.).
    applyQueuePatch: (patch) =>
      set((state) => {
        state.maxConcurrent = patch.maxConcurrent;
        sweepStalePendingEvents(state.pendingEvents, Date.now());

        for (const incoming of patch.jobs) {
          const existingIdx = state.jobs.findIndex((j) => j.jobId === incoming.jobId);
          if (existingIdx !== -1) {
            const existing = state.jobs[existingIdx];
            if (!canApplyRankedStatus(existing.status, incoming.status)) {
              continue;
            }
            existing.status = incoming.status;
            existing.progress = incoming.progress;
            existing.speed = incoming.speed ?? '';
            existing.eta = incoming.eta ?? '';
            if (incoming.error != null) {
              existing.error = incoming.error;
            }
          } else {
            // Buffer events that arrive before addJob() finishes executing.
            bufferEarlyPatch(state.pendingEvents, incoming.jobId, {
              status: incoming.status,
              progress: incoming.progress,
              speed: incoming.speed ?? '',
              eta: incoming.eta ?? '',
              error: incoming.error,
            });
          }
        }

        state.activeCount = countActiveJobs(state.jobs);
      }),

    clearCompleted: () =>
      set((state) => {
        state.jobs = state.jobs.filter(
          (j) => j.status !== 'completed' && j.status !== 'failed' && j.status !== 'cancelled'
        );
        state.activeCount = countActiveJobs(state.jobs);
      }),
  }))
);
