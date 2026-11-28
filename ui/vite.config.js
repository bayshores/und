import { defineConfig } from "vite";

// While developing the UI, run `und serve <project> --no-open --port 4399`
// in another terminal. Requests to /api are passed on to it.
const api = process.env.UND_API ?? "http://127.0.0.1:4399";

export default defineConfig({
  // Relative paths, so the same files work in the browser and in the app.
  base: "./",
  server: { proxy: { "/api": api } },
  // The three font files are small. Putting them inside the stylesheet
  // keeps the map to one script and one stylesheet, which is also what
  // lets `und export --format html` make a single file.
  build: { target: "es2022", sourcemap: false, assetsInlineLimit: 100_000 },
});
