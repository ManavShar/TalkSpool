import "@fontsource/barlow/400.css";
import "@fontsource/barlow/500.css";
import "@fontsource/barlow/600.css";
import "@fontsource/barlow-semi-condensed/600.css";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { Hud } from "./Hud";
import "./style.css";

const { label } = getCurrentWindow();
document.body.className = label;
createRoot(document.getElementById("root")!).render(label === "hud" ? <Hud /> : <App />);
