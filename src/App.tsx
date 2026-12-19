import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { SearchView } from "./components/SearchView";
import { SettingsView } from "./components/SettingsView";
import type { AppConfig, LaunchContext, SystemTheme } from "./types";

const DEFAULT_CONFIG: AppConfig = {
  language: "zh",
  theme: "system",
  autoStart: false,
  doubleCtrlEnabled: true,
  doubleCtrlMs: 380,
  pauseInFullscreen: true,
  searchKeepAliveSecs: 180,
  dialogDockEnabled: true,
  quickSwitchAutoFollow: true,
  clipboardAutoJump: true,
  clipboardAutoJumpSecs: 60,
  dialogMiddleClickMenu: true,
  explorerTypeToSearch: true,
  terminalCtrlG: true,
  maxResults: 24,
  excludePatterns: ["\\$recycle.bin\\", "\\windows\\winsxs\\"],
  extraWatchDirs: [],
  webSearches: [],
  customCommands: [],
  favorites: [],
  updateRepo: "Moebyte/RustSearch",
  updateMirror: "",
};

export const App: React.FC = () => {
  const hashMode = window.location.hash === "#settings" ? "settings" : "search";
  const [context, setContext] = useState<LaunchContext>({
    mode: hashMode,
    dialogMode: false,
    dialogHwnd: null,
    editHwnd: null,
  });
  const [config, setConfig] = useState<AppConfig>(DEFAULT_CONFIG);
  const [sysTheme, setSysTheme] = useState<SystemTheme>({
    isDark: false,
    accentColor: "#2563eb",
  });

  useEffect(() => {
    invoke<LaunchContext>("get_launch_context")
      .then(setContext)
      .catch(() => {});
    invoke<AppConfig>("get_config")
      .then(setConfig)
      .catch(() => {});
    invoke<SystemTheme>("get_system_theme")
      .then(setSysTheme)
      .catch(() => {});
  }, []);

  const isDark =
    config.theme === "dark" || (config.theme === "system" && sysTheme.isDark);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", isDark);
  }, [isDark]);

  if (context.mode === "settings") {
    return (
      <SettingsView
        dark={isDark}
        accentColor={sysTheme.accentColor}
        config={config}
        initialTab={context.initialTab}
        autoCheckUpdate={Boolean(context.autoCheckUpdate)}
        onConfigChange={setConfig}
      />
    );
  }

  return (
    <SearchView
      dark={isDark}
      accentColor={sysTheme.accentColor}
      language={config.language}
      context={context}
      onContextUpdate={setContext}
    />
  );
};
