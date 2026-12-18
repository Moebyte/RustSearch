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

export interface AppConfig {
  theme: "system" | "light" | "dark";
  autoStart: boolean;
  doubleCtrlEnabled: boolean;
  doubleCtrlMs: number;
  dialogDockEnabled: boolean;
  quickSwitchAutoFollow: boolean;
  clipboardAutoJump: boolean;
  dialogMiddleClickMenu: boolean;
  terminalCtrlG: boolean;
  maxResults: number;
  excludePatterns: string[];
  webSearches: WebSearchRule[];
  favorites: FavoriteItem[];
  updateRepo: string;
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
  volumes: VolumeStat[];
  lastScanMs: number;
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
  initialTab?: string | null;
  autoCheckUpdate?: boolean;
}

export interface SearchResultItem {
  id: string;
  kind: "calc" | "web" | "cmd" | "app" | "dir" | "file";
  name: string;
  subtitle: string;
  path: string;
  isDir: boolean;
  score: number;
  icon: string | null;
  isFavorite: boolean;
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
