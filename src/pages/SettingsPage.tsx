import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  Box, Container, Typography, TextField, Slider,
  FormLabel, Switch, FormControlLabel, Select, MenuItem, FormControl,
  CircularProgress, InputAdornment, IconButton, ToggleButtonGroup, ToggleButton,
} from '@mui/material';
import type { Theme } from '@mui/material';
import {
  FolderOpen as FolderIcon,
  CheckCircle as OkIcon,
  Error as ErrorIcon,
  Refresh as RefreshIcon,
  Description as FileIcon,
  Clear as ClearIcon,
  OpenInNew as ExternalLinkIcon,
  DarkMode as DarkModeIcon,
  LightMode as LightModeIcon,
  SettingsBrightness as SystemModeIcon,
} from '@mui/icons-material';
import { openUrl } from '@tauri-apps/plugin-opener';
import { useSettings } from '../hooks/useSettings';
import { checkBinaries, selectFolder, selectCookieFile } from '../services/tauriApi';
import { notify } from '../services/notifications';
import type { BinaryStatus, CookieBrowser, ThemeMode } from '../types/settings';
import { extractErrorMessage } from '../utils/errors';
import { SKETCH_BLUE, SKETCH_INPUT_SX, SKETCH_RADIUS } from '../utils/sketchStyles';
import toast from 'react-hot-toast';

const RETENTION_OPTIONS = [
  { value: 7, label: '7 days' },
  { value: 30, label: '30 days (default)' },
  { value: 90, label: '90 days' },
  { value: 0, label: 'Forever (never auto-delete)' },
];

const SETTINGS_SELECT_SX = {
  fontFamily: 'Patrick Hand',
  fontSize: '1rem',
  bgcolor: 'transparent',
  '& .MuiOutlinedInput-notchedOutline': {
    borderColor: 'text.primary',
    borderWidth: 2,
    borderRadius: SKETCH_RADIUS,
  },
  '&:hover .MuiOutlinedInput-notchedOutline': { borderColor: 'primary.main' },
  '&.Mui-focused .MuiOutlinedInput-notchedOutline': { borderColor: 'primary.main', borderWidth: 3 },
  '& .MuiSelect-select': { fontFamily: 'Patrick Hand' },
};

const SETTINGS_SELECT_MENU_PROPS = {
  PaperProps: {
    sx: (theme: Theme) => ({
      bgcolor: theme.palette.mode === 'dark' ? '#1c1917' : '#fdfbf7',
      border: '2px solid',
      borderColor: 'text.primary',
      borderRadius: 2,
      '& .MuiMenuItem-root': { fontFamily: 'Patrick Hand', fontSize: '1rem' },
    }),
  },
};

const SettingsPage: React.FC = () => {
  const { settings, save } = useSettings();
  const [local, setLocal] = React.useState(settings);
  const [binaryStatus, setBinaryStatus] = useState<BinaryStatus | null>(null);
  const [checkingBinaries, setCheckingBinaries] = useState(false);
  const [saving, setSaving] = useState(false);

  const isDirty = useMemo(
    () => JSON.stringify(local) !== JSON.stringify(settings),
    [local, settings]
  );

  // Sync store updates only when user has no unsaved local edits.
  const prevSettingsRef = useRef(settings);
  useEffect(() => {
    const prev = prevSettingsRef.current;
    if (prev === settings) return;
    const hadUnsavedEdits = JSON.stringify(local) !== JSON.stringify(prev);
    prevSettingsRef.current = settings;
    if (!hadUnsavedEdits) {
      setLocal(settings);
    }
  }, [settings, local]);

  const handleCheckBinaries = async () => {
    setCheckingBinaries(true);
    try {
      const status = await checkBinaries();
      setBinaryStatus(status);
    } catch {
      toast.error('Failed to check binaries');
    } finally {
      setCheckingBinaries(false);
    }
  };

  useEffect(() => { handleCheckBinaries(); }, []);

  const handleBrowseFolder = async () => {
    const folder = await selectFolder();
    if (folder) setLocal((prev) => ({ ...prev, downloadDir: folder }));
  };

  const handleBrowseCookieFile = async () => {
    const file = await selectCookieFile();
    if (file) setLocal((prev) => ({ ...prev, cookieFile: file }));
  };

  // Free, open-source extension that exports a Netscape cookies.txt in one click.
  const COOKIE_EXT_URL =
    'https://chromewebstore.google.com/detail/get-cookiestxt-locally/cclelndahbckbenkjhflpdbgdldlbecc';
  const openCookieExtension = async () => {
    try {
      await openUrl(COOKIE_EXT_URL);
    } catch {
      toast.error('Could not open browser');
    }
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      await save(local);
      toast.success('Settings saved!');
    } catch (err) {
      toast.error(extractErrorMessage(err, 'Failed to save settings'));
    } finally {
      setSaving(false);
    }
  };

  const handleSaveRef = useRef(handleSave);
  handleSaveRef.current = handleSave;

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 's') {
        e.preventDefault();
        void handleSaveRef.current();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);

  const handleThemeChange = (_: React.MouseEvent<HTMLElement>, next: ThemeMode | null) => {
    if (!next || next === local.theme) return;
    setLocal((p) => ({ ...p, theme: next }));
    void save({ theme: next }).catch((err) => {
      toast.error(extractErrorMessage(err, 'Failed to save theme'));
    });
  };

  const sectionTitle = (title: string) => (
    <Typography
      variant="caption"
      color="text.secondary"
      fontWeight={700}
      sx={{ textTransform: 'uppercase', fontSize: '0.72rem', letterSpacing: '0.1em' }}
    >
      {title}
    </Typography>
  );

  const BinaryChip: React.FC<{ name: string; found: boolean; version: string | null; path: string | null }> = ({
    name, found, version, path: _path,
  }) => (
    <Box
      sx={{
        p: 1.5,
        // Sketch card style — asymmetric wobbly corners
        borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
        border: '2px solid',
        borderColor: found ? '#10B981' : '#EF4444',
        bgcolor: found ? 'rgba(16,185,129,0.08)' : 'rgba(239,68,68,0.08)',
        boxShadow: found
          ? '3px 3px 0 0 rgba(16,185,129,0.4)'
          : '3px 3px 0 0 rgba(239,68,68,0.4)',
        display: 'flex',
        alignItems: 'center',
        gap: 1.5,
        flex: 1,
        transform: found ? 'rotate(-0.5deg)' : 'rotate(0.5deg)',
        transition: 'transform 0.2s ease',
      }}
    >
      {found ? (
        <OkIcon sx={{ color: '#10B981', fontSize: 18 }} />
      ) : (
        <ErrorIcon sx={{ color: '#EF4444', fontSize: 18 }} />
      )}
      <Box flex={1} minWidth={0}>
        <Typography variant="caption" fontWeight={700} color="text.primary" display="block">
          {name}
        </Typography>
        <Typography variant="caption" color="text.secondary" fontSize="0.72rem" sx={{ wordBreak: 'break-all' }}>
          {found ? (version || 'found') : 'Not found — will be downloaded on first use'}
        </Typography>
      </Box>
    </Box>
  );

  return (
    <Container maxWidth="sm" sx={{ py: 5 }}>
      <Typography variant="h4" fontWeight={800} color="primary" letterSpacing="-0.02em" mb={1} sx={{ fontFamily: 'Kalam', transform: 'rotate(-2deg)' }}>
        Settings
      </Typography>
      <Typography variant="h6" color="text.secondary" mb={4} sx={{ fontFamily: 'Patrick Hand' }}>
        Configure download behavior and binary paths.
      </Typography>

      <Box display="flex" flexDirection="column" gap={4}>

        {/* Appearance */}
        <Box>
          {sectionTitle('Appearance')}
          <Box className="wobbly-card" sx={{ mt: 1.5, p: 2.5, transform: 'rotate(-0.3deg)' }}>
            <FormLabel sx={{ fontSize: '1rem', color: 'text.primary', display: 'block', mb: 1, fontFamily: 'Patrick Hand', fontWeight: 600 }}>
              Theme
            </FormLabel>
            <ToggleButtonGroup
              value={local.theme ?? 'dark'}
              exclusive
              fullWidth
              aria-label="Theme mode"
              onChange={handleThemeChange}
              sx={{
                bgcolor: 'transparent',
                border: '2px solid',
                borderColor: 'text.primary',
                borderRadius: SKETCH_RADIUS,
                p: 0.5,
                gap: 0.5,
                '& .MuiToggleButton-root': {
                  border: 0,
                  borderRadius: `${SKETCH_RADIUS} !important`,
                  color: 'text.secondary',
                  fontFamily: 'Patrick Hand',
                  textTransform: 'none',
                  fontWeight: 600,
                  fontSize: '0.95rem',
                  py: 0.75,
                  gap: 0.75,
                  '&.Mui-selected': {
                    bgcolor: 'primary.main',
                    color: '#fff',
                    boxShadow: '2px 2px 0 0 rgba(0,0,0,0.8)',
                    '&:hover': { bgcolor: 'primary.main' },
                  },
                },
              }}
            >
              <ToggleButton value="system">
                <SystemModeIcon fontSize="small" /> System
              </ToggleButton>
              <ToggleButton value="dark">
                <DarkModeIcon fontSize="small" /> Dark
              </ToggleButton>
              <ToggleButton value="light">
                <LightModeIcon fontSize="small" /> Light
              </ToggleButton>
            </ToggleButtonGroup>
          </Box>
        </Box>

        {/* Downloads */}
        <Box>
          {sectionTitle('Downloads')}
          <Box className="wobbly-card" sx={{ mt: 1.5, p: 2.5, display: 'flex', flexDirection: 'column', gap: 2 }}>
            <Box>
              <FormLabel sx={{ fontSize: '1rem', color: 'text.primary', display: 'block', mb: 1, fontFamily: 'Patrick Hand', fontWeight: 600 }}>
              Download Folder
            </FormLabel>
            <TextField
              fullWidth
              size="small"
              value={local.downloadDir ?? ''}
              onChange={(e) => setLocal((p) => ({ ...p, downloadDir: e.target.value }))}
              placeholder="Default: ~/Downloads"
              InputProps={{
                endAdornment: (
                  <InputAdornment position="end">
                    {local.downloadDir ? (
                      <IconButton
                        size="small"
                        aria-label="Reset download folder to default"
                        onClick={() => setLocal((p) => ({ ...p, downloadDir: '' }))}
                        sx={{ color: 'text.secondary' }}
                        title="Reset to default"
                      >
                        <ClearIcon fontSize="small" />
                      </IconButton>
                    ) : null}
                    <IconButton
                      size="small"
                      aria-label="Browse download folder"
                      onClick={handleBrowseFolder}
                      sx={{ color: 'text.secondary' }}
                      title="Choose folder"
                    >
                      <FolderIcon fontSize="small" />
                    </IconButton>
                  </InputAdornment>
                ),
              }}
              sx={{
                '& .MuiOutlinedInput-root': {
                  bgcolor: 'transparent', fontFamily: 'Patrick Hand', fontSize: '1rem',
                  '& fieldset': { 
                    borderColor: 'text.primary', borderWidth: 2, borderStyle: 'solid',
                    borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
                  },
                  '&:hover fieldset': { borderColor: 'primary.main' },
                  '&.Mui-focused fieldset': { borderColor: 'primary.main', borderWidth: 3 },
                },
              }}
            />
            </Box>
            <Box mt={3}>
              <FormLabel sx={{ fontSize: '1rem', color: 'text.primary', display: 'block', mb: 0.5, fontFamily: 'Patrick Hand', fontWeight: 600 }}>
                Concurrent Downloads: {local.maxConcurrentDownloads}
              </FormLabel>
              <Slider
                value={local.maxConcurrentDownloads}
                min={1} max={5} step={1} marks
                onChange={(_, v) => setLocal((p) => ({ ...p, maxConcurrentDownloads: v as number }))}
                sx={{
                  color: 'primary.main',
                  '& .MuiSlider-thumb': {
                    width: 24, height: 24,
                    border: '2px solid',
                    borderColor: 'text.primary',
                    bgcolor: 'background.paper',
                    boxShadow: '1px 1px 0px rgba(0,0,0,0.5)',
                  },
                  '& .MuiSlider-markLabel': { color: 'text.secondary', fontSize: '0.9rem', fontFamily: 'Patrick Hand' },
                }}
              />
            </Box>

            <Box>
              <FormLabel sx={{ fontSize: '1rem', color: 'text.primary', display: 'block', mb: 1, fontFamily: 'Patrick Hand', fontWeight: 600 }}>
                File Naming Template
              </FormLabel>
              <TextField
                fullWidth size="small"
                value={local.fileNameTemplate}
                onChange={(e) => setLocal((p) => ({ ...p, fileNameTemplate: e.target.value }))}
                placeholder="%(title)s.%(ext)s"
                sx={{
                  '& .MuiOutlinedInput-root': {
                    bgcolor: 'transparent', fontSize: '1rem', fontFamily: 'Patrick Hand',
                    '& fieldset': { 
                      borderColor: 'text.primary', borderWidth: 2, borderStyle: 'solid',
                      borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
                    },
                    '&:hover fieldset': { borderColor: 'primary.main' },
                    '&.Mui-focused fieldset': { borderColor: 'primary.main', borderWidth: 3 },
                  },
                }}
              />
              <Typography variant="caption" color="text.secondary" fontSize="0.8rem" mt={0.5} display="block" sx={{ fontFamily: 'Patrick Hand' }}>
                yt-dlp output template. Use %(title)s, %(uploader)s, %(id)s, %(ext)s, etc.
              </Typography>
            </Box>

            {/* Cookie Browser picker */}
            <Box>
              <FormLabel sx={{ fontSize: '1rem', color: 'text.primary', display: 'block', mb: 0.5, fontFamily: 'Patrick Hand', fontWeight: 600 }}>
                🍪 Cookie Browser
              </FormLabel>
              <Typography variant="caption" color="text.secondary" display="block" mb={1} sx={{ fontFamily: 'Patrick Hand', fontSize: '0.85rem' }}>
                Only needed for private/login-required Instagram &amp; Twitter/X posts. Public videos work with None. Pick the browser you're signed into.
              </Typography>
              <FormControl fullWidth size="small">
                <Select
                  value={local.cookieBrowser ?? 'none'}
                  onChange={(e) => setLocal((p) => ({ ...p, cookieBrowser: e.target.value as CookieBrowser }))}
                  sx={SETTINGS_SELECT_SX}
                  MenuProps={SETTINGS_SELECT_MENU_PROPS}
                >
                  {[
                    { value: 'none',    label: '🚫 None (public videos only)' },
                    { value: 'chrome',  label: '🌐 Google Chrome' },
                    { value: 'edge',    label: '🌀 Microsoft Edge' },
                    { value: 'firefox', label: '🦊 Mozilla Firefox' },
                    { value: 'brave',   label: '🦁 Brave' },
                    { value: 'opera',   label: '🅾️ Opera' },
                    { value: 'safari',  label: '🧭 Safari (macOS only)' },
                  ].map(({ value, label }) => (
                    <MenuItem key={value} value={value}>{label}</MenuItem>
                  ))}
                </Select>
              </FormControl>
            </Box>

            {/* cookies.txt file picker (bulletproof fallback) */}
            <Box>
              <FormLabel sx={{ fontSize: '1rem', color: 'text.primary', display: 'block', mb: 0.5, fontFamily: 'Patrick Hand', fontWeight: 600 }}>
                🗂️ cookies.txt File <Box component="span" sx={{ fontSize: '0.8rem', color: 'text.secondary' }}>(advanced — most reliable)</Box>
              </FormLabel>
              <Typography variant="caption" color="text.secondary" display="block" mb={1} sx={{ fontFamily: 'Patrick Hand', fontSize: '0.85rem' }}>
                Use this when the Cookie Browser option fails (common on Windows with Chrome/Edge). A cookies.txt file always works and takes priority over the browser setting above.
              </Typography>
              <TextField
                fullWidth
                size="small"
                value={local.cookieFile ?? ''}
                onChange={(e) => setLocal((p) => ({ ...p, cookieFile: e.target.value }))}
                placeholder="No file selected — using browser cookies"
                InputProps={{
                  readOnly: true,
                  endAdornment: (
                    <InputAdornment position="end">
                      {local.cookieFile ? (
                        <IconButton size="small" aria-label="Clear cookies file" onClick={() => setLocal((p) => ({ ...p, cookieFile: '' }))} sx={{ color: 'text.secondary' }} title="Clear">
                          <ClearIcon fontSize="small" />
                        </IconButton>
                      ) : null}
                      <IconButton size="small" aria-label="Choose cookies.txt file" onClick={handleBrowseCookieFile} sx={{ color: 'text.secondary' }} title="Choose cookies.txt">
                        <FileIcon fontSize="small" />
                      </IconButton>
                    </InputAdornment>
                  ),
                }}
                sx={{
                  '& .MuiOutlinedInput-root': {
                    bgcolor: 'transparent', fontFamily: 'Patrick Hand', fontSize: '1rem',
                    '& fieldset': {
                      borderColor: 'text.primary', borderWidth: 2, borderStyle: 'solid',
                      borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
                    },
                    '&:hover fieldset': { borderColor: 'primary.main' },
                    '&.Mui-focused fieldset': { borderColor: 'primary.main', borderWidth: 3 },
                  },
                }}
              />

              {/* How-to guide: one-click export, no editing required */}
              <Box sx={{ mt: 1.5, p: 1.5, borderRadius: 2, border: '2px dashed', borderColor: 'text.secondary', opacity: 0.95 }}>
                <Typography variant="caption" sx={{ fontFamily: 'Patrick Hand', fontSize: '0.9rem', fontWeight: 600, display: 'block', mb: 0.5 }}>
                  How to get a cookies.txt file (1 minute, no tech skills):
                </Typography>
                <Typography component="div" variant="caption" color="text.secondary" sx={{ fontFamily: 'Patrick Hand', fontSize: '0.85rem', lineHeight: 1.6 }}>
                  1. Install the free <strong>“Get cookies.txt LOCALLY”</strong> browser extension.<br />
                  2. Log in to the site (Instagram, X, YouTube…) in that browser.<br />
                  3. Click the extension icon → <strong>Export</strong> → it saves a <code>cookies.txt</code>.<br />
                  4. Come back here and click the 📄 button to pick that file.
                </Typography>
                <IconButton
                  size="small"
                  aria-label="Get cookies.txt browser extension"
                  onClick={openCookieExtension}
                  sx={{
                    mt: 1, px: 1.5, py: 0.5, borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
                    border: '2px solid', borderColor: 'primary.main', color: 'primary.main',
                    fontFamily: 'Patrick Hand', fontSize: '0.85rem', gap: 0.5,
                  }}
                >
                  <ExternalLinkIcon fontSize="small" /> Get the extension
                </IconButton>
              </Box>
            </Box>
          </Box>
        </Box>

        {/* Notifications & History */}
        <Box>
          {sectionTitle('Notifications & History')}
          <Box className="wobbly-card" sx={{ mt: 1.5, p: 2.5, display: 'flex', flexDirection: 'column', gap: 0.5, transform: 'rotate(-0.5deg)' }}>
            <FormControlLabel
              control={
                <Switch
                  checked={local.showNotifications}
                  onChange={(e) => {
                    const on = e.target.checked;
                    setLocal((p) => ({ ...p, showNotifications: on }));
                    // Fire a test notification when enabling, so the user can confirm it works.
                    if (on) void notify('Notifications enabled', 'You will be notified when downloads finish.');
                  }}
                  size="small" sx={{ '& .MuiSwitch-switchBase.Mui-checked': { color: 'primary.main' }, '& .MuiSwitch-switchBase.Mui-checked + .MuiSwitch-track': { bgcolor: 'primary.main' } }}
                />
              }
              label={<Typography variant="body2" color="text.primary" sx={{ fontFamily: 'Patrick Hand', fontSize: '1.1rem' }}>Show desktop notifications</Typography>}
            />
            <FormControlLabel
              control={
                <Switch
                  checked={local.keepHistory}
                  onChange={(e) => setLocal((p) => ({ ...p, keepHistory: e.target.checked }))}
                  size="small" sx={{ '& .MuiSwitch-switchBase.Mui-checked': { color: 'primary.main' }, '& .MuiSwitch-switchBase.Mui-checked + .MuiSwitch-track': { bgcolor: 'primary.main' } }}
                />
              }
              label={<Typography variant="body2" color="text.primary" sx={{ fontFamily: 'Patrick Hand', fontSize: '1.1rem' }}>Keep download history</Typography>}
            />
            <Box mt={1.5}>
              <FormLabel sx={{ fontSize: '1rem', color: local.keepHistory ? 'text.primary' : 'text.disabled', display: 'block', mb: 0.75, fontFamily: 'Patrick Hand', fontWeight: 600 }}>
                History Retention
              </FormLabel>
              <FormControl fullWidth size="small" disabled={!local.keepHistory}>
                <Select
                  inputProps={{ 'aria-label': 'History retention' }}
                  value={local.historyRetentionDays ?? 30}
                  onChange={(e) =>
                    setLocal((p) => ({ ...p, historyRetentionDays: Number(e.target.value) }))
                  }
                  sx={SETTINGS_SELECT_SX}
                  MenuProps={SETTINGS_SELECT_MENU_PROPS}
                >
                  {RETENTION_OPTIONS.map((opt) => (
                    <MenuItem key={opt.value} value={opt.value}>{opt.label}</MenuItem>
                  ))}
                  {!RETENTION_OPTIONS.some((opt) => opt.value === (local.historyRetentionDays ?? 30)) && (
                    <MenuItem value={local.historyRetentionDays}>
                      {local.historyRetentionDays} days
                    </MenuItem>
                  )}
                </Select>
              </FormControl>
            </Box>
          </Box>
        </Box>

        {/* Binaries */}
        <Box>
          {sectionTitle('Binaries')}
          <Box className="wobbly-card" sx={{ mt: 1.5, p: 2.5 }}>
            <Box display="flex" alignItems="center" justifyContent="space-between" mb={2}>
              <Typography variant="body2" color="text.primary" sx={{ fontFamily: 'Patrick Hand', fontSize: '1.1rem', fontWeight: 600 }}>Binary Status</Typography>
              <IconButton size="small" aria-label="Refresh binary status" onClick={handleCheckBinaries} disabled={checkingBinaries}
                sx={{ color: 'text.secondary' }}>
                {checkingBinaries ? <CircularProgress size={16} /> : <RefreshIcon fontSize="small" />}
              </IconButton>
            </Box>

            {binaryStatus ? (
              <Box display="flex" gap={1.5}>
                <BinaryChip name="yt-dlp" found={binaryStatus.ytdlp.found} version={binaryStatus.ytdlp.version} path={binaryStatus.ytdlp.path} />
                <BinaryChip name="ffmpeg" found={binaryStatus.ffmpeg.found} version={binaryStatus.ffmpeg.version} path={binaryStatus.ffmpeg.path} />
              </Box>
            ) : (
              <Box display="flex" alignItems="center" justifyContent="center" py={2}>
                <CircularProgress size={24} sx={{ color: SKETCH_BLUE }} />
              </Box>
            )}

            {binaryStatus && (!binaryStatus.ytdlp.found || !binaryStatus.ffmpeg.found) && (
              <Box
                sx={{
                  mt: 2,
                  p: 1.5,
                  border: '2px dashed',
                  borderColor: 'primary.main',
                  borderRadius: '255px 15px 225px 15px/15px 225px 15px 255px',
                  bgcolor: 'rgba(59,130,246,0.06)',
                  display: 'flex',
                  alignItems: 'flex-start',
                  gap: 1,
                }}
              >
                <Typography sx={{ fontSize: '1.2rem', lineHeight: 1 }}>ℹ️</Typography>
                <Typography variant="body2" color="primary.main" sx={{ fontFamily: 'Patrick Hand', fontSize: '1rem' }}>
                  Missing binaries will be downloaded automatically on your first download.
                </Typography>
              </Box>
            )}

            <Box
              sx={{
                my: 2.5,
                borderBottom: '2px dashed',
                borderBottomColor: 'text.primary',
                opacity: 0.3,
              }}
            />

            <Typography variant="caption" color="text.primary" display="block" mb={1.5} fontWeight={600} sx={{ fontFamily: 'Patrick Hand', fontSize: '1rem' }}>
              Override Paths (leave empty for auto-detection)
            </Typography>

            <Box display="flex" flexDirection="column" gap={1.5}>
              {[
                { label: 'yt-dlp Path', key: 'ytdlpPath' as const, placeholder: 'e.g. C:\\tools\\yt-dlp.exe' },
                { label: 'ffmpeg Path', key: 'ffmpegPath' as const, placeholder: 'e.g. C:\\tools\\ffmpeg.exe' },
              ].map(({ label, key, placeholder }) => (
                <Box key={key}>
                  <FormLabel sx={{ fontSize: '1rem', color: 'text.primary', display: 'block', mb: 0.75, fontFamily: 'Patrick Hand' }}>
                    {label}
                  </FormLabel>
                  <TextField
                    fullWidth size="small"
                    value={local[key]}
                    onChange={(e) => setLocal((p) => ({ ...p, [key]: e.target.value }))}
                    placeholder={placeholder}
                    sx={SKETCH_INPUT_SX}
                  />
                </Box>
              ))}
            </Box>
          </Box>
        </Box>

        {/* Save */}
        {isDirty && (
          <Typography
            variant="caption"
            sx={{
              display: 'block',
              textAlign: 'center',
              color: '#F59E0B',
              fontFamily: 'Patrick Hand',
              fontSize: '0.95rem',
              mt: 1,
            }}
          >
            You have unsaved changes
          </Typography>
        )}
        <Box
          component="button"
          className="sketch-button"
          onClick={handleSave}
          disabled={saving}
          sx={{
            py: 1.5,
            width: '100%',
            mt: isDirty ? 1 : 2,
          }}
        >
          {saving ? 'Saving…' : 'Save Settings'}
        </Box>
      </Box>
    </Container>
  );
};

export default SettingsPage;
