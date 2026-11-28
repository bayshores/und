import { render } from "preact";
import { App } from "./App";
import "./styles.css";

// The map is dark unless the user picked the light colors earlier. Set
// that before anything is drawn, so the screen does not flash.
document.documentElement.dataset.theme = localStorage.getItem("und-theme") === "light" ? "light" : "dark";

render(<App />, document.getElementById("app")!);
