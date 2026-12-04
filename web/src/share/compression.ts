export async function deflateRaw(bytes: Uint8Array): Promise<Uint8Array> {
  const stream = new ReadableStream<BufferSource>({
    start(controller) {
      controller.enqueue(Uint8Array.from(bytes));
      controller.close();
    },
  }).pipeThrough(new CompressionStream("deflate-raw"));
  const chunks: Uint8Array[] = [];
  let length = 0;
  const reader = stream.getReader();
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    const chunk = value instanceof Uint8Array
      ? value
      : new Uint8Array(value as ArrayBuffer);
    chunks.push(chunk);
    length += chunk.length;
  }
  const output = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    output.set(chunk, offset);
    offset += chunk.length;
  }
  return output;
}

export async function inflateRaw(
  bytes: Uint8Array,
  maxOutputBytes: number,
  label = "firmware",
): Promise<Uint8Array> {
  let reader: ReadableStreamDefaultReader<Uint8Array> | undefined;
  try {
    const stream = new ReadableStream<BufferSource>({
      start(controller) {
        controller.enqueue(Uint8Array.from(bytes));
        controller.close();
      },
    }).pipeThrough(new DecompressionStream("deflate-raw"));
    reader = stream.getReader();
    const chunks: Uint8Array[] = [];
    let length = 0;
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      length += value.length;
      if (length > maxOutputBytes) {
        void reader.cancel();
        throw new Error(`Decompressed ${label} is too large.`);
      }
      chunks.push(value);
    }
    const output = new Uint8Array(length);
    let offset = 0;
    for (const chunk of chunks) {
      output.set(chunk, offset);
      offset += chunk.length;
    }
    return output;
  } catch (error) {
    if (error instanceof Error && /too large/i.test(error.message)) throw error;
    throw new Error(`Corrupt compressed ${label}.`, { cause: error });
  } finally {
    reader?.releaseLock();
  }
}
