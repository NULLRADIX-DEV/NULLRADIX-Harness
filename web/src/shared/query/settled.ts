// The result of a mutation call, or null when it failed; the state of the mutation shows why.
export async function settled<T>(call: Promise<T>): Promise<T | null> {
  try {
    return await call;
  } catch {
    return null;
  }
}
