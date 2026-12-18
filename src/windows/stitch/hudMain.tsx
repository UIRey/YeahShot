import "@/lib/appearance";
import {FloatingGlass} from "@/components/glass/FloatingGlass";
import React from "react";
import ReactDOM from "react-dom/client";
import { StitchHudApp } from "./StitchHudApp";
import "@/styles/index.css";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode><FloatingGlass/>
    <StitchHudApp />
  </React.StrictMode>
);
