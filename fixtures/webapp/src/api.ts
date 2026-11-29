import { getJson, postJson } from "./client";

const BASE = "http://localhost:8000";

export async function createScan(): Promise<string> {
  const data = await postJson<{ id: string }>("/scans");
  return data.id;
}

export function uploadVideo(scanId: string, video: Blob) {
  const form = new FormData();
  form.append("file", video);
  return fetch(`${BASE}/scans/${scanId}/video`, { method: "POST", body: form });
}

export function getScan(scanId: string) {
  return getJson(`/scans/${scanId}`);
}

export function listScans(limit = 10) {
  return getJson(`/scans?limit=${limit}`);
}
