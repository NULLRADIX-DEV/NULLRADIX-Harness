const ALPHABET = 'abcdefghijklmnopqrstuvwxyz0123456789';
const PREFIX = 'nullradix-';
const SUFFIX_LENGTH = 12;
// bytes from here up would make the first letters of the alphabet likelier
const BYTE_LIMIT = 256 - (256 % ALPHABET.length);

// A hard-to-guess ntfy topic: the prefix and twelve letters or digits.
export function generateTopic(
  fill: (bytes: Uint8Array<ArrayBuffer>) => void = (bytes) => {
    crypto.getRandomValues(bytes);
  },
): string {
  let suffix = '';
  while (suffix.length < SUFFIX_LENGTH) {
    const bytes = new Uint8Array(SUFFIX_LENGTH * 2);
    fill(bytes);
    for (const byte of bytes) {
      if (byte < BYTE_LIMIT && suffix.length < SUFFIX_LENGTH) {
        suffix += ALPHABET.charAt(byte % ALPHABET.length);
      }
    }
  }
  return PREFIX + suffix;
}
