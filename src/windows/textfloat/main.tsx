import "@/lib/appearance";
import {FloatingGlass} from "@/components/glass/FloatingGlass";
import React from "react";
import ReactDOM from "react-dom/client";
import { TextFloatApp } from "./TextFloatApp";
import "@/styles/index.css";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode><FloatingGlass/>
    <TextFloatApp />
  </React.StrictMode>
);
