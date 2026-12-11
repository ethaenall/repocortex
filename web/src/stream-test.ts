// Browser adaptation of Ky test/stream.ts at d89c8c8d. MIT, see public/licenses/ky.txt.
// A mocked fetch supplies the decoded stream, exactly as in the upstream regression.
// The Ky code, including its progress callbacks, is real in both variants.
import omitted from "../fixtures/ky/omitted.js";
import restored from "../fixtures/ky/restored.js";

type Progress = {
  percent: number;
  transferredBytes: number;
  totalBytes: number;
};
export async function testDownload(
  restore: boolean,
  encoded: boolean,
  chunks: number,
) {
  const ky = restore ? restored : omitted;
  const events: Progress[] = [];
  const length = chunks * 1024;
  const text = await ky("https://example.com", {
    fetch: async () => {
      const body = new ReadableStream<Uint8Array>({
        start(c) {
          for (let i = 0; i < chunks; i++) c.enqueue(new Uint8Array(1024));
          c.close();
        },
      });
      const headers = new Headers({
        "content-length": encoded ? "64" : String(length),
      });
      if (encoded) headers.set("content-encoding", "gzip");
      return new Response(body, { headers });
    },
    onDownloadProgress(p) {
      events.push({ ...p });
    },
  }).text();
  const errors = events.map((e, i) => {
    if (i === events.length - 1)
      return (
        e.percent !== 1 ||
        e.totalBytes !== length ||
        e.transferredBytes !== length
      );
    return encoded
      ? e.percent !== 0 || e.totalBytes !== 0
      : e.totalBytes !== length ||
          Math.abs(e.percent - e.transferredBytes / length) > 1e-8;
  });
  if (text.length !== length || events.length !== chunks)
    throw Error("The browser did not preserve the input chunks.");
  return { events, errors, pass: errors.every((e) => !e), length };
}
