export type CaptureMode = "screenshot" | "translate" | "color_picker" | "ocr";
export type GlassTier = "L2" | "L1" | "L0";
export type ColorFormat = "HEX" | "RGB" | "HSL" | "OKLCH";
export type ColorSampleSize = 1 | 3 | 5;
export type PinKind = "image" | "translate" | "color";
export type HistoryKind = "translate" | "screenshot" | "gif" | "color";

export interface HotkeySettings {
  translateCapture: string;
  screenshotCapture: string;
  nestedCapture: string;
  boardToggle: string;
  gifStop:string; gifPause:string; boardTrace:string;
  colorPicker: string;
  repeatTranslate: string;
  clipboardTranslate: string; clipboardHistory:string;
}

export interface BoardViewport {
  panX: number;
  panY: number;
  zoom: number;
}

export interface BoardGroup {
  id: string;
  name: string;
}

export type BoardItemKind = "image" | "gif" | "text";
export type BoardTextStyle = "note" | "code" | "link" | "color" | "translate";

export interface BoardItem {
  id: string;
  kind?: BoardItemKind;
  width: number;
  height: number;
  x: number;
  y: number;
  displayW: number;
  displayH: number;
  zIndex: number;
  depth: number;
  isCollage: boolean;
  createdLabel: string;
  pinnedPos?: boolean;
  groupId?: string | null;
  textContent?: string | null;
  textSecondary?: string | null;
  textStyle?: BoardTextStyle | null;
  sourceLabel?: string | null;
}

export interface BoardStateDto {
  importReport?: {added:number; skipped:number; truncated:boolean};
  revisionOwners?: Record<string, string>;
  saveFailed?: boolean;
  loadFailed?: boolean;
  version?: number;
  boardId?: string;
  boardName?: string;
  items: BoardItem[];
  groups: BoardGroup[];
  viewport: BoardViewport;
  arrangeMode: "auto" | "free";
  showGrid: boolean;
  alwaysOnTop: boolean;
  hideOnCapture: boolean;
  incognito: boolean;
  maxItems: number;
}

export interface ModelProfileDto {
  id: string;
  name: string;
  providerId: string;
  apiBaseUrl: string;
  apiModel: string;
  hasApiKey: boolean;
}

export type ExportImageFormat = "png" | "jpeg" | "webp";
export type ExportScaleMode = "physical" | "logical";
export type OcrTier = "fast" | "balanced" | "ultra";

export interface OcrTierStatusDto {
  tier: OcrTier;
  title: string;
  summary: string;
  memoryHint: string;
  bundled: boolean;
  installed: boolean;
  active: boolean;
  totalBytes: number;
  diskBytes: number;
}

export interface OcrModelsStatusDto {
  activeTier: OcrTier;
  engineLoaded: boolean;
  modelsDir: string;
  tiers: OcrTierStatusDto[];
}

export interface OcrModelDownloadProgress {
  tier: OcrTier;
  fileName: string;
  fileIndex: number;
  fileCount: number;
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
  phase: "downloading" | "verifying" | "done" | "cancelled" | "error";
  message?: string | null;
}

export interface SettingsDto {
  hotkeys: HotkeySettings;
  screenshotDir: string;
  glassTier: GlassTier;
  adaptiveGlass: boolean;
  colorFormat: ColorFormat;
  ocrIdleUnloadSecs: number;
  ocrTier: OcrTier;
  targetLang: string;
  providerId: string;
  apiBaseUrl: string;
  apiModel: string;
  hasApiKey: boolean;
  proxyUrl: string;
  autostart: boolean;
  promptTemplateId: string;
  customPrompt: string;
  aiPhraseAlign: boolean;
  activeProfileId: string;
  modelProfiles: ModelProfileDto[];
  vlmEnabled: boolean;
  vlmProviderId: string;
  vlmBaseUrl: string;
  vlmModel: string;
  hasVlmApiKey: boolean;
  vlmMaxEdgePx: number;
  incognitoMode: boolean; paperPins:boolean; clipboardHistoryEnabled:boolean; clipboardLimit:number; clipboardMb:number;
  historyMaxMb: number;
  historyRetentionDays: number;
  strictHotkeyHook: boolean;
  imageFormat: ExportImageFormat;
  imageQuality: number;
  exportScaleMode: ExportScaleMode;
  isPortable: boolean;
  appVersion: string;
}

export interface UpdateSettingsPayload {
  hotkeys: HotkeySettings;
  screenshotDir: string;
  glassTier: GlassTier;
  adaptiveGlass: boolean;
  colorFormat: ColorFormat;
  ocrIdleUnloadSecs: number;
  ocrTier: OcrTier;
  targetLang: string;
  providerId: string;
  apiBaseUrl: string;
  apiModel: string;
  apiKeyPlain?: string;
  clearApiKey?: boolean;
  proxyUrl: string;
  autostart: boolean;
  promptTemplateId: string;
  customPrompt: string;
  aiPhraseAlign: boolean;
  vlmEnabled: boolean;
  vlmProviderId: string;
  vlmBaseUrl: string;
  vlmModel: string;
  vlmApiKeyPlain?: string;
  clearVlmApiKey?: boolean;
  vlmMaxEdgePx: number;
  incognitoMode: boolean; paperPins:boolean; clipboardHistoryEnabled:boolean; clipboardLimit:number; clipboardMb:number;
  historyMaxMb: number;
  historyRetentionDays: number;
  strictHotkeyHook: boolean;
  imageFormat: ExportImageFormat;
  imageQuality: number;
  exportScaleMode: ExportScaleMode;
}

export interface RuntimeGlassStatus {
  activeTier: GlassTier;
  configuredTier: GlassTier;
  adaptiveEnabled: boolean;
  lastFps: number;
}

export interface MonitorInfo {
  id: number;
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
  scaleFactor: number;
  isPrimary: boolean;
}

export interface MonitorRegion {
  x: number;
  y: number;
  width: number;
  height: number;
  scaleFactor: number;
  isPrimary: boolean;
}

export type DetectedRegionKind =
  | "viewport"
  | "panel"
  | "card"
  | "window"
  | "taskbar"
  | "monitor";

export interface DetectedWindow {
  x: number;
  y: number;
  width: number;
  height: number;
  title: string;
  kind?: DetectedRegionKind | string;
  zOrder?: number;
  source?: string;
}

export interface CaptureRegionsUpdatedPayload {
  sessionId: number;
  regions: DetectedWindow[];
}

export interface PhysicalRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface CaptureReadyPayload {
  id: number;
  mode: CaptureMode;
  width: number;
  height: number;
  originX: number;
  originY: number;
  scaleFactor: number;
  cursorX: number;
  cursorY: number;
  glassTier: GlassTier;
  adaptiveGlass: boolean;
  vlmEnabled: boolean;
  aiPhraseAlign: boolean;
  nestDepth: number;
  nestedHotkey: string;
  promptTemplateId: string;
  colorFormat: ColorFormat;
  targetLang: string;
  monitors: MonitorRegion[];
  detectedWindows: DetectedWindow[];
  gifRecording?: boolean;
  autoSelectRect: PhysicalRect | null;
}

export interface ParagraphBlock {
  id: number;
  x: number;
  y: number;
  width: number;
  height: number;
  avgLineHeightPx: number;
  fontSizePx?: number;
  fontWeight?: number;
  lineCount: number;
  rawText: string;
  bgColor: string;
  textColor: string;
  isComplexBg: boolean;
}

export interface OcrSelectionResultDto {
  blocks: ParagraphBlock[];
  elapsedMs: number;
  engineName: string;
}

export type TranslateEvent =
  | { type: "ocrStarted" }
  | {
      type: "ocrCompleted";
      blocks: ParagraphBlock[];
      elapsedMs: number;
      engineName: string;
      detectedTargetLang: string;
      providerLabel: string;
    }
  | {
      type: "blockDelta";
      blockId: number;
      delta: string;
    }
  | {
      type: "blockDone";
      blockId: number;
    }
  | {
      type: "finished";
      totalMs: number;
      providerLabel: string;
    }
  | {
      type: "error";
      message: string;
    };

export interface ApiTestResult {
  ok: boolean;
  latencyMs: number;
  message: string;
}

export interface ColorPinInfo {
  hex: string;
  rgb: string;
  hsl: string;
  oklch: string;
  textColor: string;
  contrastWhite: string;
  contrastBlack: string;
}

export interface PinMetaDto {
  frost?:number[];
  cornerRadius?: number;
  tack?: string; quickPin?:boolean;
  id: string;
  kind: PinKind;
  width: number;
  height: number;
  blocks: ParagraphBlock[];
  translations: Record<number, string>;
  colorInfo: ColorPinInfo | null;
}

export interface HistoryItem {
  id: string;
  kind: HistoryKind;
  createdAt: number;
  createdLabel: string;
  favorite: boolean;
  sourceText: string;
  translatedText: string;
  targetLang: string;
  engineLabel: string;
  width: number;
  height: number;
  savedPath: string;
  thumbFile: string;
  colorHex: string;
  colorRgb: string;
  colorHsl: string;
  colorOklch: string;
  contrastWhite: string;
  contrastBlack: string;
}

export interface HistoryStats {
  totalCount: number;
  translateCount: number;
  screenshotCount: number;
  gifCount: number;
  colorCount: number;
  favoriteCount: number;
  storageBytes: number;
}

export interface HistoryQueryResult {
  pending?: boolean;
  items: HistoryItem[];
  stats: HistoryStats;
}

export interface ClipboardSnapshotDto {
  kind: "image" | "text" | "empty";
  text: string;
  imageDataUrl: string;
  width: number;
  height: number;
}

export interface WorkbenchTranslateResult {
  sourceText: string;
  translatedText: string;
  targetLang: string;
  engineLabel: string;
  elapsedMs: number;
  blocks: ParagraphBlock[];
  translations: Record<number, string>;
}

/** Selection rectangle in CSS logical pixels relative to unified overlay viewport */
export interface LogicalRect {
  x: number;
  y: number;
  width: number;
  height: number;
}


export interface AlignedPhraseUnit {
  orig: string;
  trans: string;
}

export interface AlignedPairDto {
  id: number;
  links?: [number[], number[]][];
  units: AlignedPhraseUnit[];
}

export type StitchMode = "scroll1d" | "pan2d";

export type GifRecPhase = "ready" | "recording" | "paused" | "encoding" | "done";

export interface GifRecStatusDto {
  captureFailed?: boolean;
  streamSupported: boolean;
  streamEnabled: boolean;
  frameDelaysMs:number[];
  stripCount:number;
  phase: GifRecPhase;
  fps: number;
  scalePreset: string;
  showCursor: boolean;
  width: number;
  height: number;
  rawWidth: number;
  rawHeight: number;
  frameCount: number;
  elapsedMs: number;
  maxDurationSecs: number;
  estimatedKb: number;
  finalBytes: number;
  encodeProgress: number;
  previewVersion: number;
  savedPath: string;
  error: string | null;
}

export interface HoleMarkerDto {
  normX: number;
  normY: number;
  normW: number;
  normH: number;
  repairable: boolean;
}

export interface StitchStatusDto {
  active: boolean;
  mode: StitchMode;
  paused: boolean;
  frameCount: number;
  canvasWidth: number;
  canvasHeight: number;
  previewVersion: number;
  vpNormX: number;
  vpNormY: number;
  vpNormW: number;
  vpNormH: number;
  cropNormX: number;
  cropNormY: number;
  cropNormW: number;
  cropNormH: number;
  cropWidth: number;
  cropHeight: number;
  cropAreaPct: number;
  badRatioPct: number;
  holeMarkers: HoleMarkerDto[];
  hint: string;
}
