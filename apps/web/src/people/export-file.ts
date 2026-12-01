/** `bosco-export-<name>-<local date>.json`, the name reduced to ASCII letters and digits. */
export function exportFileName(name: string, now = new Date()): string {
  const slug = name
    .normalize('NFKD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '');
  const pad = (value: number) => String(value).padStart(2, '0');
  const date = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
  return `bosco-export-${slug || 'person'}-${date}.json`;
}

/** Hands a file to the browser's download, under the given name. */
export function saveFile(file: Blob, name: string): void {
  const url = URL.createObjectURL(file);
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  link.click();
  // Some browsers read the blob after click() returns: revoke it later, not now.
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
