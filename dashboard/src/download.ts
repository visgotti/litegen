/** Save `blob` as a file called `name`. */
export function saveFile(blob: Blob, name: string): void {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  link.click();
  // The download has its own hold on the data once it has started.
  setTimeout(() => URL.revokeObjectURL(url), 0);
}

/** `logs-20261223.csv`. */
export function datedName(what: string, now: Date = new Date()): string {
  return `${what}-${now.toISOString().slice(0, 10).replace(/-/g, '')}.csv`;
}
