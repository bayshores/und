import { render } from "preact";
import { App } from "./App";
import { readStorage } from "./storage";
import "./styles.css";

// The map is dark unless the user picked the light colors earlier. Set
// that before anything is drawn, so the screen does not flash.
document.documentElement.dataset.theme = readStorage("und-theme") === "light" ? "light" : "dark";

render(<App />, document.getElementById("app")!);
