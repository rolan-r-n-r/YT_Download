import React, { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import {
  Box, Container, Typography, IconButton, Tooltip,
  Table, TableBody, TableCell, TableHead, TableRow,
  Chip, Button, TextField, InputAdornment,
  Dialog, DialogTitle, DialogContent, DialogActions,
} from '@mui/material';
import { useVirtualizer } from '@tanstack/react-virtual';
import { measureNonZeroElement, observeNonZeroRect } from '../utils/virtualizer';
import {
  Delete as DeleteIcon,
  DeleteSweep as ClearIcon,
  FolderOpen as FolderIcon,
  Search as SearchIcon,
  Clear as ClearSearchIcon,
  ContentCopy as CopyIcon,
  Replay as RedownloadIcon,
} from '@mui/icons-material';
import { getHistory, deleteHistoryItem, clearHistory } from '../services/tauriApi';
import type { HistoryItem } from '../types/download';
import { formatDate, formatDuration, formatFileSize, truncate } from '../utils/formatters';
import { extractErrorMessage, openContainingFolder } from '../utils/errors';
import { SKETCH_INPUT_SX, SKETCH_RADIUS } from '../utils/sketchStyles';
import toast from 'react-hot-toast';

const VIRTUALIZE_THRESHOLD = 50;
const PAGE_SIZE = 50;
type HistoryFilter = 'all' | 'video' | 'audio';

function mergeUniqueHistory(existing: HistoryItem[], incoming: HistoryItem[]): HistoryItem[] {
  const seen = new Set(existing.map((i) => i.jobId));
  const merged = [...existing];
  for (const item of incoming) {
    if (!seen.has(item.jobId)) {
      seen.add(item.jobId);
      merged.push(item);
    }
  }
  return merged;
}

const HistoryPage: React.FC = () => {
  const navigate = useNavigate();
  const [items, setItems] = useState<HistoryItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [page, setPage] = useState(0);
  const [hasMore, setHasMore] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [formatFilter, setFormatFilter] = useState<HistoryFilter>('all');
  const [clearDialogOpen, setClearDialogOpen] = useState(false);
  const [clearing, setClearing] = useState(false);
  const tableContainerRef = useRef<HTMLDivElement>(null);

  const filteredItems = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return items.filter((item) => {
      if (formatFilter === 'video' && item.audioOnly) return false;
      if (formatFilter === 'audio' && !item.audioOnly) return false;
      if (!q) return true;
      return (
        item.title.toLowerCase().includes(q) ||
        (item.uploader ?? '').toLowerCase().includes(q) ||
        item.format.toLowerCase().includes(q)
      );
    });
  }, [items, searchQuery, formatFilter]);

  const shouldVirtualize = filteredItems.length > VIRTUALIZE_THRESHOLD;

  const rowVirtualizer = useVirtualizer({
    count: shouldVirtualize ? filteredItems.length : 0,
    getScrollElement: () => tableContainerRef.current,
    estimateSize: () => 68,
    overscan: 6,
    initialRect: { width: 900, height: 600 },
    observeElementRect: observeNonZeroRect,
    measureElement: measureNonZeroElement,
  });

  useEffect(() => {
    let cancelled = false;
    getHistory(0, PAGE_SIZE)
      .then((batch) => {
        if (cancelled) return;
        setItems(batch);
        setPage(0);
        setHasMore(batch.length === PAGE_SIZE);
      })
      .catch((err) => {
        if (!cancelled) {
          toast.error(extractErrorMessage(err, 'Failed to load download history'));
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const handleLoadMore = async () => {
    if (loadingMore || !hasMore) return;
    setLoadingMore(true);
    const nextPage = page + 1;
    try {
      const batch = await getHistory(nextPage, PAGE_SIZE);
      setItems((prev) => mergeUniqueHistory(prev, batch));
      setPage(nextPage);
      setHasMore(batch.length === PAGE_SIZE);
    } catch (err) {
      toast.error(extractErrorMessage(err, 'Failed to load more history'));
    } finally {
      setLoadingMore(false);
    }
  };

  const handleDelete = async (jobId: string) => {
    try {
      await deleteHistoryItem(jobId);
      setItems((prev) => prev.filter((i) => i.jobId !== jobId));
    } catch (err) {
      toast.error(extractErrorMessage(err, 'Failed to delete history item'));
    }
  };

  const handleConfirmClear = async () => {
    if (clearing) return;
    setClearing(true);
    try {
      await clearHistory();
      setItems([]);
      setPage(0);
      setHasMore(false);
      setClearDialogOpen(false);
      toast.success('Download history cleared');
    } catch (err) {
      toast.error(extractErrorMessage(err, 'Failed to clear history'));
    } finally {
      setClearing(false);
    }
  };

  const handleCopyUrl = async (url: string) => {
    try {
      await navigator.clipboard.writeText(url);
      toast.success('URL copied to clipboard');
    } catch {
      toast.error('Could not copy URL');
    }
  };

  const handleRedownload = (url: string) => {
    navigate('/', { state: { redownloadUrl: url } });
  };

  const handleOpenFolder = async (filePath: string) => {
    try {
      await openContainingFolder(filePath);
    } catch (err) {
      toast.error(extractErrorMessage(err, 'Failed to open folder'));
    }
  };

  const renderHistoryRow = (item: HistoryItem, idx?: number) => (
    <TableRow
      key={item.jobId}
      ref={idx !== undefined ? rowVirtualizer.measureElement : undefined}
      data-index={idx}
      sx={{
        '&:hover': { bgcolor: 'rgba(0,0,0,0.02)' },
        '& td': { borderBottom: '1px solid rgba(0,0,0,0.1)', fontFamily: 'Patrick Hand', fontSize: '1rem' },
        '.dark-mode & td': { borderBottom: '1px solid rgba(255,255,255,0.1)' }
      }}
    >
      {/* Video info */}
      <TableCell sx={{ py: 1.5 }}>
        <Box display="flex" alignItems="center" gap={1.5}>
          {item.thumbnail && (
            <Box
              sx={{
                flexShrink: 0,
                bgcolor: '#fff',
                p: '3px',
                pb: '8px',
                border: '1px solid rgba(0,0,0,0.12)',
                boxShadow: '1px 2px 4px rgba(0,0,0,0.15)',
                transform: 'rotate(-1.5deg)',
                borderRadius: '2px',
              }}
            >
              <Box
                component="img"
                src={item.thumbnail}
                alt={item.title}
                sx={{ width: 48, height: 27, display: 'block', objectFit: 'cover' }}
              />
            </Box>
          )}
          <Box>
            <Typography variant="body2" fontWeight={600} fontSize="0.82rem">
              {truncate(item.title, 50)}
            </Typography>
            {item.uploader && (
              <Typography variant="caption" color="text.secondary" fontSize="0.72rem">
                {item.uploader}
                {item.duration ? ` · ${formatDuration(item.duration)}` : ''}
              </Typography>
            )}
          </Box>
        </Box>
      </TableCell>

      {/* Format */}
      <TableCell sx={{ py: 1.5 }}>
        <Chip
          size="small"
          label={
            item.audioOnly
              ? `🎵 ${(item.format || 'mp3').toUpperCase()}`
              : `📹 ${item.quality} ${(item.format || 'mp4').toUpperCase()}`
          }
          sx={{
            height: 22,
            fontSize: '0.72rem',
            fontFamily: 'Patrick Hand',
            fontWeight: 700,
            bgcolor: 'transparent',
            color: item.audioOnly ? '#A78BFA' : '#60A5FA',
            border: `2px solid ${item.audioOnly ? '#A78BFA' : '#60A5FA'}`,
            borderRadius: SKETCH_RADIUS,
            '& .MuiChip-label': { px: 1 },
          }}
        />
      </TableCell>

      {/* File size */}
      <TableCell sx={{ py: 1.5 }}>
        <Typography variant="caption" color="text.secondary" fontSize="0.78rem">
          {item.fileSize ? formatFileSize(item.fileSize) : '—'}
        </Typography>
      </TableCell>

      {/* Date */}
      <TableCell sx={{ py: 1.5 }}>
        <Typography variant="caption" color="text.secondary" fontSize="0.75rem">
          {formatDate(item.completedAt || item.createdAt)}
        </Typography>
      </TableCell>

      {/* Actions */}
      <TableCell sx={{ py: 1.5 }}>
        <Box display="flex" gap={0.5}>
          <Tooltip title="Re-download">
            <IconButton
              size="small"
              aria-label={`Re-download ${item.title}`}
              onClick={() => handleRedownload(item.url)}
              sx={{ color: 'text.secondary', '&:hover': { color: 'primary.main' } }}
            >
              <RedownloadIcon sx={{ fontSize: 16 }} />
            </IconButton>
          </Tooltip>
          <Tooltip title="Copy URL">
            <IconButton
              size="small"
              aria-label={`Copy URL for ${item.title}`}
              onClick={() => handleCopyUrl(item.url)}
              sx={{ color: 'text.secondary', '&:hover': { color: 'primary.main' } }}
            >
              <CopyIcon sx={{ fontSize: 16 }} />
            </IconButton>
          </Tooltip>
          {item.filePath && (
            <Tooltip title="Open folder">
              <IconButton
                size="small"
                aria-label={`Open folder for ${item.title}`}
                onClick={() => handleOpenFolder(item.filePath!)}
                sx={{ color: 'text.secondary', '&:hover': { color: '#10B981' } }}
              >
                <FolderIcon sx={{ fontSize: 16 }} />
              </IconButton>
            </Tooltip>
          )}
          <Tooltip title="Delete from history">
            <IconButton
              size="small"
              aria-label={`Delete ${item.title} from history`}
              onClick={() => handleDelete(item.jobId)}
              sx={{ color: 'text.secondary', '&:hover': { color: '#EF4444' } }}
            >
              <DeleteIcon sx={{ fontSize: 16 }} />
            </IconButton>
          </Tooltip>
        </Box>
      </TableCell>
    </TableRow>
  );

  const virtualRows = shouldVirtualize ? rowVirtualizer.getVirtualItems() : [];
  const paddingTop = virtualRows.length > 0 ? virtualRows[0].start : 0;
  const paddingBottom =
    virtualRows.length > 0
      ? Math.max(0, rowVirtualizer.getTotalSize() - virtualRows[virtualRows.length - 1].end)
      : 0;

  return (
    <Container maxWidth="lg" sx={{ py: 5 }}>
      <Box display="flex" alignItems="center" justifyContent="space-between" mb={4}>
        <Box>
          <Typography variant="h4" fontWeight={800} color="primary" letterSpacing="-0.02em" sx={{ fontFamily: 'Kalam', transform: 'rotate(-2deg)' }}>
            Download History
          </Typography>
          <Typography variant="h6" color="text.secondary" mt={0.5} sx={{ fontFamily: 'Patrick Hand' }}>
            {items.length} completed download{items.length !== 1 ? 's' : ''}
          </Typography>
        </Box>
        {items.length > 0 && (
          <Button
            size="small"
            className="sketch-button"
            startIcon={<ClearIcon />}
            onClick={() => setClearDialogOpen(true)}
            sx={{
              py: 0.5,
              fontSize: '0.9rem',
            }}
          >
            Clear all
          </Button>
        )}
      </Box>

      {/* Search & format filters */}
      {!loading && items.length > 0 && (
        <Box display="flex" gap={1.5} alignItems="center" mb={3} flexWrap="wrap">
          <TextField
            size="small"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Escape' && searchQuery) {
                e.preventDefault();
                setSearchQuery('');
              }
            }}
            placeholder="Search by title, channel, or format…"
            inputProps={{ 'aria-label': 'Search download history' }}
            InputProps={{
              startAdornment: (
                <InputAdornment position="start">
                  <SearchIcon fontSize="small" sx={{ color: 'text.secondary' }} />
                </InputAdornment>
              ),
              endAdornment: searchQuery ? (
                <InputAdornment position="end">
                  <IconButton
                    size="small"
                    aria-label="Clear history search"
                    onClick={() => setSearchQuery('')}
                  >
                    <ClearSearchIcon fontSize="small" />
                  </IconButton>
                </InputAdornment>
              ) : null,
            }}
            sx={{ ...SKETCH_INPUT_SX, flex: 1, minWidth: 240 }}
          />
          <Box display="flex" gap={0.75}>
            {(
              [
                { key: 'all', label: 'All' },
                { key: 'video', label: 'Video' },
                { key: 'audio', label: 'Audio' },
              ] as const
            ).map(({ key, label }) => {
              const selected = formatFilter === key;
              return (
                <Chip
                  key={key}
                  label={label}
                  size="small"
                  onClick={() => setFormatFilter(key)}
                  sx={{
                    fontFamily: 'Patrick Hand',
                    fontSize: '0.9rem',
                    fontWeight: 700,
                    border: '2px solid',
                    borderColor: selected ? 'primary.main' : 'text.primary',
                    bgcolor: selected ? 'primary.main' : 'transparent',
                    color: selected ? '#fff' : 'text.primary',
                    borderRadius: SKETCH_RADIUS,
                  }}
                />
              );
            })}
          </Box>
        </Box>
      )}

      {loading ? (
        <Box textAlign="center" py={10} color="text.secondary">
          <Typography>Loading history…</Typography>
        </Box>
      ) : items.length === 0 ? (
        <Box
          textAlign="center"
          py={12}
          color="text.primary"
          sx={{
            border: '2px dashed',
            borderColor: 'text.primary',
            borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
            fontFamily: 'Patrick Hand',
          }}
        >
          <Typography variant="h2" sx={{ mb: 2, opacity: 0.8, color: 'primary.main', fontFamily: 'Kalam' }}>📋</Typography>
          <Typography variant="h6" fontWeight={600} color="text.primary" mb={1} sx={{ fontFamily: 'Patrick Hand' }}>
            No download history yet
          </Typography>
          <Typography variant="body2" color="text.secondary">
            Completed downloads will appear here.
          </Typography>
        </Box>
      ) : filteredItems.length === 0 ? (
        <Box
          textAlign="center"
          py={8}
          sx={{
            border: '2px dashed',
            borderColor: 'text.primary',
            borderRadius: SKETCH_RADIUS,
            fontFamily: 'Patrick Hand',
          }}
        >
          <Typography variant="h6" color="text.primary" mb={1.5} sx={{ fontFamily: 'Patrick Hand' }}>
            No matching history items
          </Typography>
          <Button
            size="small"
            variant="outlined"
            onClick={() => {
              setSearchQuery('');
              setFormatFilter('all');
            }}
            sx={{ fontFamily: 'Patrick Hand', borderRadius: SKETCH_RADIUS }}
          >
            Reset filters
          </Button>
        </Box>
      ) : (
        <>
          <Box
            ref={tableContainerRef}
            className="wobbly-card"
            sx={{
              overflow: 'auto',
              maxHeight: shouldVirtualize ? '65vh' : undefined,
              p: 2,
            }}
          >
            <Table stickyHeader={shouldVirtualize}>
              <TableHead>
                <TableRow sx={{ bgcolor: 'transparent' }}>
                  {['Video', 'Format', 'Size', 'Date', ''].map((h) => (
                    <TableCell
                      key={h}
                      sx={{
                        bgcolor: 'background.paper',
                        color: 'text.secondary',
                        fontSize: '0.9rem',
                        fontFamily: 'Kalam',
                        fontWeight: 700,
                        textTransform: 'uppercase',
                        borderBottom: '2px dashed',
                        borderBottomColor: 'text.primary',
                        py: 1.5,
                      }}
                    >
                      {h}
                    </TableCell>
                  ))}
                </TableRow>
              </TableHead>
              <TableBody>
                {shouldVirtualize ? (
                  <>
                    {paddingTop > 0 && (
                      <TableRow aria-hidden="true">
                        <TableCell colSpan={5} sx={{ height: `${paddingTop}px`, p: 0, border: 0 }} />
                      </TableRow>
                    )}
                    {virtualRows.map((vRow) => {
                      const item = filteredItems[vRow.index];
                      return item ? renderHistoryRow(item, vRow.index) : null;
                    })}
                    {paddingBottom > 0 && (
                      <TableRow aria-hidden="true">
                        <TableCell colSpan={5} sx={{ height: `${paddingBottom}px`, p: 0, border: 0 }} />
                      </TableRow>
                    )}
                  </>
                ) : (
                  filteredItems.map((item) => renderHistoryRow(item))
                )}
              </TableBody>
            </Table>
          </Box>

          {hasMore && (
            <Box display="flex" justifyContent="center" mt={3}>
              <Button
                variant="outlined"
                onClick={handleLoadMore}
                disabled={loadingMore}
                sx={{
                  fontFamily: 'Patrick Hand',
                  fontSize: '1rem',
                  fontWeight: 700,
                  border: '2px solid',
                  borderColor: 'text.primary',
                  color: 'text.primary',
                  borderRadius: SKETCH_RADIUS,
                  px: 3,
                  '&:hover': { borderColor: 'primary.main', color: 'primary.main', borderWidth: 2 },
                }}
              >
                {loadingMore ? 'Loading…' : 'Load more'}
              </Button>
            </Box>
          )}
        </>
      )}

      {/* Clear all confirmation dialog */}
      <Dialog
        open={clearDialogOpen}
        onClose={() => {
          if (!clearing) setClearDialogOpen(false);
        }}
        aria-labelledby="clear-history-dialog-title"
        PaperProps={{
          sx: {
            border: '2px solid',
            borderColor: 'text.primary',
            borderRadius: SKETCH_RADIUS,
          },
        }}
      >
        <DialogTitle id="clear-history-dialog-title" sx={{ fontFamily: 'Kalam', fontWeight: 700 }}>
          Clear download history?
        </DialogTitle>
        <DialogContent>
          <Typography variant="body2" color="text.secondary" sx={{ fontFamily: 'Patrick Hand', fontSize: '1rem' }}>
            This permanently removes all entries from your download history. Downloaded files on disk are not deleted.
          </Typography>
        </DialogContent>
        <DialogActions sx={{ px: 3, pb: 2 }}>
          <Button
            onClick={() => setClearDialogOpen(false)}
            disabled={clearing}
            sx={{ fontFamily: 'Patrick Hand', color: 'text.secondary' }}
          >
            Cancel
          </Button>
          <Button
            onClick={handleConfirmClear}
            disabled={clearing}
            variant="contained"
            color="error"
            sx={{ fontFamily: 'Patrick Hand', borderRadius: SKETCH_RADIUS }}
          >
            {clearing ? 'Clearing…' : 'Clear History'}
          </Button>
        </DialogActions>
      </Dialog>
    </Container>
  );
};

export default HistoryPage;
