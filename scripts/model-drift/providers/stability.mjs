// Stability AI — carries no model since 2026-12-23. Its release notes of
// December 10, 2026 ("Image, 3D and legacy API retirement"): every endpoint
// under /v2beta/stable-image and /v2beta/3d, /v2alpha, and the v1 REST and gRPC
// APIs are gone ("Requests to these endpoints no longer succeed."), and "The
// Stability AI API now focuses on audio". Its ten rows are in
// litegen-core/tests/fixtures/retired-models.yaml. The adapter stays
// registered, so this definition watches for an image API that comes back.
//
//  - release-notes: index: the markdown twin of the release notes, where
//    Stability announces launches and retirements. Each `**date**` line and the
//    title under it, so a new notice shows up as a changed snapshot. Most will
//    be about audio, which litegen does not carry.
//
// Don't read a spec here instead. https://api.stability.ai/v2alpha/openapi still
// answered 200 with every Stable Image route on 2026-12-23, thirteen days after
// they were shut off (each answers 410 "This endpoint has been retired."), so a
// check on it said "unchanged" while no request worked.

// release-notes.md: each entry opens with a bold date on its own line
// (`**April 17, 2025**`) and a one-line title after it.
const DATE_LINE = /^\*\*([A-Z][a-z]{2,8}\.? \d{1,2}(?:st|nd|rd|th)?,? \d{4})\*\*\s*$/;
function releaseNotes(md) {
  const lines = md.split('\n');
  const notes = [];
  lines.forEach((line, i) => {
    const date = line.match(DATE_LINE)?.[1];
    if (!date) return;
    const title = lines.slice(i + 1).find((l) => l.trim())?.trim().replace(/^#+\s*/, '');
    notes.push(`${date} · ${title ?? '(untitled)'}`);
  });
  if (notes.length === 0) throw new Error('release-notes.md has no `**date**` entries — restructured');
  return notes;
}

export default {
  provider: 'stability',
  models: {},
  sources: [
    {
      key: 'release-notes',
      index: true,
      url: 'https://docs.stability.ai/release-notes.md',
      expect: 'text',
      extract: (md) => releaseNotes(md),
      snapshot: (md) => releaseNotes(md).join('\n') + '\n',
    },
  ],
  acknowledged: [],
};
