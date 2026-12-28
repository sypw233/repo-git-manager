export async function mapPool<T>(
  items: readonly T[],
  concurrency: number,
  worker: (item: T, index: number) => Promise<void>,
  onProgress?: (done: number, total: number) => void,
): Promise<void> {
  const total = items.length
  let cursor = 0
  let done = 0
  const workers = Math.max(1, Math.min(concurrency, total))

  const run = async (): Promise<void> => {
    while (true) {
      const index = cursor++
      if (index >= total) return
      await worker(items[index]!, index)
      done++
      onProgress?.(done, total)
    }
  }

  await Promise.all(Array.from({ length: workers }, () => run()))
}
