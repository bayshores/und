// The one place that knows where the server is.
const BASE = "http://localhost:8000";

export async function getJson<T>(path: string): Promise<T> {
  const response = await fetch(`${BASE}${path}`);
  return (await response.json()) as T;
}

export async function postJson<T>(path: string, body?: unknown): Promise<T> {
  const response = await fetch(`${BASE}${path}`, { method: "POST", body: JSON.stringify(body) });
  return (await response.json()) as T;
}
