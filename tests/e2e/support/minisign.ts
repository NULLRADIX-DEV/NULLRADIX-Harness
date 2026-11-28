import { createHash, createPrivateKey, generateKeyPairSync, randomBytes, sign } from 'node:crypto';

// A throwaway minisign key pair for tests; the secret half never leaves the process.
export function testKey() {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  const raw = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32);
  const id = randomBytes(8);
  const secret = createPrivateKey(privateKey.export({ format: 'pem', type: 'pkcs8' }));
  const publicLine = Buffer.concat([Buffer.from('Ed'), id, raw]).toString('base64');

  // Prehashed signature of the bytes with a trusted comment of file name and digest.
  function signFile(bytes: Buffer, file: string, digest?: string): Buffer {
    const hash = createHash('blake2b512').update(bytes).digest();
    const signature = sign(null, hash, secret);
    const comment = `file:${file} sha256:${digest ?? createHash('sha256').update(bytes).digest('hex')}`;
    const global = sign(null, Buffer.concat([signature, Buffer.from(comment)]), secret);
    const head = Buffer.concat([Buffer.from('ED'), id, signature]).toString('base64');
    return Buffer.from(
      `untrusted comment: test\n${head}\ntrusted comment: ${comment}\n${global.toString('base64')}\n`,
    );
  }

  return { publicKey: publicLine, signFile };
}
