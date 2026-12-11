import { describe, expect, it, vi } from 'vitest';
import { generateTopic } from './ntfyTopic';

describe('generateTopic', () => {
  it('is nullradix- and twelve lowercase letters or digits', () => {
    for (let round = 0; round < 50; round += 1) {
      expect(generateTopic()).toMatch(/^nullradix-[a-z0-9]{12}$/);
    }
  });

  it('is not the same twice', () => {
    expect(generateTopic()).not.toBe(generateTopic());
  });

  it('takes its bytes from the system random source', () => {
    const source = vi.spyOn(crypto, 'getRandomValues');
    generateTopic();
    expect(source).toHaveBeenCalled();
    source.mockRestore();
  });

  it('maps bytes to the alphabet in order', () => {
    const topic = generateTopic((bytes) => {
      bytes.forEach((_, index) => {
        bytes[index] = index;
      });
    });
    expect(topic).toBe('nullradix-abcdefghijkl');
  });

  it('skips the bytes that would favour the first characters', () => {
    // 252 to 255 would map to a to d a second time
    const topic = generateTopic((bytes) => {
      bytes.fill(255);
      bytes.set([252, 253, 254, 255, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11], 0);
    });
    expect(topic).toBe('nullradix-abcdefghijkl');
  });

  it('asks again when the first bytes are not enough', () => {
    let calls = 0;
    const topic = generateTopic((bytes) => {
      calls += 1;
      bytes.fill(255);
      if (calls === 2) bytes.fill(35);
    });
    expect(calls).toBe(2);
    expect(topic).toBe('nullradix-999999999999');
  });
});
