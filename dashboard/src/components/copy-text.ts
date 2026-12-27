/**
 * Puts `text` on the clipboard, for a press on `from`. A page that came over
 * plain HTTP has no clipboard of its own: there it is done the older way,
 * which copies what is selected. Resolves to whether it went through.
 */
export async function copyText(text: string, from: HTMLElement): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const field = document.createElement('textarea');
    field.value = text;
    field.setAttribute('aria-hidden', 'true');
    field.style.cssText = 'position: fixed; top: 0; opacity: 0;';
    // Beside the button, since nothing outside an open dialog can be selected.
    from.after(field);
    field.select();
    const copied = document.execCommand('copy');
    field.remove();
    from.focus();
    return copied;
  }
}
