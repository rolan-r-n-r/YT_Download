/**
 * Client-side URL validator for supported platforms.
 * The Rust backend also validates — this is just for fast UX feedback.
 */

// NOTE: Keep this list in sync with ALLOWED_DOMAINS in
// src-tauri/src/security/url_validator.rs — the backend is the authority,
// this copy only exists for fast client-side UX feedback.
const SUPPORTED_DOMAINS = [
  'youtube.com',
  'youtu.be',
  'www.youtube.com',
  'm.youtube.com',
  'music.youtube.com',
  'vimeo.com',
  'www.vimeo.com',
  'soundcloud.com',
  'www.soundcloud.com',
  'twitter.com',
  'x.com',
  'www.twitter.com',
  'instagram.com',
  'www.instagram.com',
  'dailymotion.com',
  'www.dailymotion.com',
  'twitch.tv',
  'www.twitch.tv',
  'reddit.com',
  'www.reddit.com',
  'v.redd.it',
  'tiktok.com',
  'www.tiktok.com',
  'bilibili.com',
  'www.bilibili.com',
  'nicovideo.jp',
  'www.nicovideo.jp',
  'odysee.com',
  'rumble.com',
];

export function isValidUrl(url: string): boolean {
  try {
    const parsed = new URL(url.trim());
    if (parsed.protocol !== 'https:') return false;
    return SUPPORTED_DOMAINS.some(
      (domain) => parsed.hostname === domain || parsed.hostname.endsWith(`.${domain}`)
    );
  } catch {
    return false;
  }
}

export function isPlaylistUrl(url: string): boolean {
  try {
    const parsed = new URL(url.trim());
    return parsed.searchParams.has('list');
  } catch {
    return false;
  }
}
