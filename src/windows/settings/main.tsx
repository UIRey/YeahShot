import "@/lib/appearance";
import React from "react";
import ReactDOM from "react-dom/client";
import "@/styles/index.css";
import { SettingsApp } from "./SettingsApp";

class SettingsBoundary extends React.Component<React.PropsWithChildren, {failed: boolean}> {
  state = {failed: false};
  static getDerivedStateFromError() { return {failed: true}; }
  render() {
    if (!this.state.failed) return this.props.children;
    return <div className="prism-shell-bg grid h-screen place-content-center gap-4 text-center" role="alert">
      <p>设置界面未能正常显示</p>
      <button className="glass-btn-sky rounded-xl px-4 py-2" onClick={() => location.reload()}>重新加载</button>
    </div>;
  }
}

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <SettingsBoundary><SettingsApp /></SettingsBoundary>
  </React.StrictMode>
);
