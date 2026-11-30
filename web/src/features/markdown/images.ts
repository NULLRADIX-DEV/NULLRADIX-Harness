import { api } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';

// Same limit as the daemon; a larger paste is refused before it is sent.
export const IMAGE_MAX_BYTES = 5 * 1024 * 1024;
export const IMAGE_TYPES: readonly string[] = ['image/png', 'image/jpeg', 'image/webp'];

// Stores a pasted image and returns the address to link it with.
export async function uploadImage(file: Blob): Promise<string> {
  const image = unwrap(
    await api.POST('/api/v1/images', {
      // the schema types a byte list, the body is the file itself
      body: [],
      bodySerializer: () => file,
      headers: { 'content-type': 'application/octet-stream' },
    }),
  );
  return image.url;
}

// Image files of a paste or drop, in order.
export function imageFiles(items: DataTransfer | null): File[] {
  if (!items) return [];
  return Array.from(items.files).filter((file) => file.type.startsWith('image/'));
}
