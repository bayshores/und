import { test } from "node:test";
import assert from "node:assert/strict";
import { uploadVideo } from "./api";

test("uploadVideo sends the video with the file field", async () => {
  const fetch = globalThis.fetch;
  globalThis.fetch = async (_url, options) => {
    assert.equal(options?.method, "POST");
    assert.ok(options?.body instanceof FormData);
    assert.ok(options.body.get("file") instanceof Blob);
    return new Response();
  };
  try {
    await uploadVideo("scan-1", new Blob(["video"]));
  } finally {
    globalThis.fetch = fetch;
  }
});
