import { describe, expect, it } from 'vitest';
import { isPlaylistUrl, isValidUrl } from '../validators';

describe('validators', () => {
  it('accepts HTTPS URLs across all supported platforms and subdomains', () => {
    const validUrls = [
      'https://youtube.com/watch?v=dQw4w9WgXcQ',
      'https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42s',
      'https://m.youtube.com/watch?v=dQw4w9WgXcQ',
      'https://music.youtube.com/watch?v=dQw4w9WgXcQ',
      'https://youtu.be/dQw4w9WgXcQ',
      'https://vimeo.com/123456',
      'https://www.vimeo.com/123456',
      'https://soundcloud.com/artist/track',
      'https://www.soundcloud.com/artist/track',
      'https://twitter.com/user/status/12345',
      'https://www.twitter.com/user/status/12345',
      'https://x.com/user/status/12345',
      'https://instagram.com/reel/abc',
      'https://www.instagram.com/reel/abc',
      'https://dailymotion.com/video/x8abc',
      'https://www.dailymotion.com/video/x8abc',
      'https://twitch.tv/videos/123',
      'https://www.twitch.tv/videos/123',
      'https://clips.twitch.tv/FunClip',
      'https://reddit.com/r/videos/comments/abc/test',
      'https://www.reddit.com/r/videos/comments/abc/test',
      'https://v.redd.it/abcdef',
      'https://tiktok.com/@user/video/123',
      'https://www.tiktok.com/@user/video/123',
      'https://bilibili.com/video/BV1abc',
      'https://www.bilibili.com/video/BV1abc',
      'https://nicovideo.jp/watch/sm123',
      'https://www.nicovideo.jp/watch/sm123',
      'https://odysee.com/@channel/video',
      'https://rumble.com/v123-clip.html',
    ];

    for (const url of validUrls) {
      expect(isValidUrl(url), `expected valid URL: ${url}`).toBe(true);
    }
  });

  it('rejects non-HTTPS schemes, lookalike hosts, and invalid strings', () => {
    const invalidUrls = [
      '',
      '   ',
      'not a url',
      'http://www.youtube.com/watch?v=dQw4w9WgXcQ',
      'file:///C:/Windows/System32/calc.exe',
      'javascript:alert(1)',
      'https://notyoutube.com/watch?v=123',
      'https://youtube.com.evil.example/watch?v=123',
      'https://evil.com/video.mp4',
    ];

    for (const url of invalidUrls) {
      expect(isValidUrl(url), `expected invalid URL: ${url}`).toBe(false);
    }
  });

  it('detects playlist URLs via query param only', () => {
    expect(isPlaylistUrl('https://www.youtube.com/playlist?list=PL12345')).toBe(true);
    expect(isPlaylistUrl('https://www.youtube.com/watch?v=abc&list=PL12345')).toBe(true);
    expect(isPlaylistUrl('https://www.youtube.com/watch?v=abc')).toBe(false);
    expect(isPlaylistUrl('not a valid url')).toBe(false);
  });
});
