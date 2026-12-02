import { describe, expect, it } from 'vitest';
import {
  formatDate,
  formatDuration,
  formatFileSize,
  formatSpeed,
  truncate,
} from '../formatters';

describe('formatters', () => {
  it('formats durations across seconds, minutes, and hours', () => {
    expect(formatDuration(0)).toBe('0:00');
    expect(formatDuration(-5)).toBe('0:00');
    expect(formatDuration(65)).toBe('1:05');
    expect(formatDuration(3661)).toBe('1:01:01');
  });

  it('normalizes download speed units and sentinel values', () => {
    expect(formatSpeed('')).toBe('');
    expect(formatSpeed('0')).toBe('');
    expect(formatSpeed('Unknown')).toBe('');
    expect(formatSpeed('Complete')).toBe('');
    expect(formatSpeed('2.5MiB/s')).toBe('2.5 MB/s');
    expect(formatSpeed('512KiB/s')).toBe('512 KB/s');
    expect(formatSpeed('1.2GiB/s')).toBe('1.2 GB/s');
    expect(formatSpeed('800B/s')).toBe('800 B/s');
  });

  it('formats byte sizes and handles empty/zero inputs', () => {
    expect(formatFileSize(0)).toBe('—');
    expect(formatFileSize(-10)).toBe('—');
    expect(formatFileSize(512)).toBe('512.0 B');
    expect(formatFileSize(1024)).toBe('1.0 KB');
    expect(formatFileSize(1048576)).toBe('1.0 MB');
  });

  it('handles zero timestamp and string truncation cleanly', () => {
    expect(formatDate(0)).toBe('—');
    expect(formatDate(1_700_000_000_000)).not.toBe('—');
    expect(truncate('short', 10)).toBe('short');
    expect(truncate('exact-ten!', 10)).toBe('exact-ten!');
    expect(truncate('hello world!', 8)).toBe('hello w…');
  });
});
