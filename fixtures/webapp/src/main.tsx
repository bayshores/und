import { createScan, uploadVideo } from "./api";

export async function start(video: Blob) {
  const id = await createScan();
  await uploadVideo(id, video);
}
