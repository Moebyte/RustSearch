export interface SystemTheme {
  isDark: boolean;
  accentColor: string;
}

export interface WebSearchRule {
  keyword: string;
  name: string;
  urlTemplate: string;
}

export interface FavoriteItem {
  name: string;
  path: string;
  isDir: boolean;
}

export interface CustomCommand {
  keyword: string;
  name: string;
  program: string;
  args: string;
}

export interface AppConfig {
  language: "zh" | "en";
  theme: "system" | "light" | "dark";
  autoStart: boolean;
  doubleCtrlEnabled: boolean;
  doubleCtrlMs: number;
  pauseInFullscreen: boolean;
  searchKeepAliveSecs: number;
  dialogDockEnabled: boolean;
  quickSwitchAutoFollow: boolean;
  clipboardAutoJump: boolean;
  clipboardAutoJumpSecs: number;
  dialogMiddleClickMenu: boolean;
  explorerTypeToSearch: boolean;
  terminalCtrlG: boolean;
  maxResults: number;
  excludePatterns: string[];
  extraWatchDirs: string[];
  webSearches: WebSearchRule[];
  customCommands: CustomCommand[];
  favorites: FavoriteItem[];
  updateRepo: string;
  updateMirror: string;
}

export interface RuntimeInfo {
  version: string;
  configPath: string;
  isPortable: boolean;
  serviceExePath: string;
}

export interface VolumeStat {
  drive: string;
  count: number;
  usnActive: boolean;
}

export interface ServiceStatus {
  ready: boolean;
  scanning: boolean;
  totalEntries: number;
  extraEntries: number;
  volumes: VolumeStat[];
  lastScanMs: number;
  loadedFromSnapshot: boolean;
}

export interface ServiceOverview {
  installed: boolean;
  running: boolean;
  pipeConnected: boolean;
  serviceExeFound: boolean;
  serviceExePath: string;
  indexStatus: ServiceStatus | null;
}

export interface LaunchContext {
  mode: "search" | "settings";
  dialogMode: boolean;
  dialogHwnd: number | null;
  editHwnd: number | null;
  scopeDir?: string | null;
  initialQuery?: string | null;
  initialTab?: string | null;
  autoCheckUpdate?: boolean;
}

export interface SearchResultItem {
  id: string;
  kind: "calc" | "web" | "cmd" | "custom" | "app" | "dir" | "file";
  name: string;
  subtitle: string;
  path: string;
  isDir: boolean;
  score: number;
  icon: string | null;
  isFavorite: boolean;
  inScope?: boolean;
  learned?: boolean;
}

export interface SearchResponse {
  items: SearchResultItem[];
  elapsedMs: number;
  serviceConnected: boolean;
  totalIndexed: number;
}

export interface FileMetaInfo {
  exists: boolean;
  isDir: boolean;
  sizeDisplay: string;
  modifiedDisplay: string;
  extension: string;
  isFavorite: boolean;
  isExecutable: boolean;
}

export interface DirPreviewEntry {
  name: string;
  isDir: boolean;
}

export interface FilePreview {
  kind: "image" | "text" | "dir" | "unsupported";
  title: string;
  subtitle: string;
  dataUrl: string | null;
  text: string | null;
  truncated: boolean;
  dirEntries: DirPreviewEntry[];
}

export interface ShellMenuItem {
  cmdId: number;
  label: string;
  pinyin: string;
  icon: string | null;
  hasSubmenu: boolean;
  children: ShellMenuItem[];
}

export interface ShellMenuResponse {
  sessionId: number;
  items: ShellMenuItem[];
}
