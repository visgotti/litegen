// A session's browser, in words a person knows, from its User-Agent header.

/** In the order that tells them apart: most name several others too. */
const BROWSERS: Array<[RegExp, string]> = [
  [/\bEdg(?:e|A|iOS)?\//, 'Edge'], [/\bOPR\//, 'Opera'], [/\b(?:Firefox|FxiOS)\//, 'Firefox'], [/\b(?:Chrome|CriOS)\//, 'Chrome'], [/\bSafari\//, 'Safari'],
];
const SYSTEMS: Array<[RegExp, string]> = [
  [/\b(?:iPhone|iPad)\b/, 'iOS'], [/\bAndroid\b/, 'Android'], [/\bWindows\b/, 'Windows'], [/\bMac OS X\b/, 'macOS'], [/\bCrOS\b/, 'ChromeOS'], [/\bLinux\b/, 'Linux'],
];

/** `Firefox on Linux`; a program's own name (`curl`); or that it did not say. */
export function browserName(userAgent: string | null | undefined): string {
  if (!userAgent) return 'Unknown browser';
  const browser = BROWSERS.find(([is]) => is.test(userAgent))?.[1];
  if (!browser) return userAgent.split(/[/\s]/, 1)[0];
  const system = SYSTEMS.find(([is]) => is.test(userAgent))?.[1];
  return system ? `${browser} on ${system}` : browser;
}
