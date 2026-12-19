// Mirrors src-tauri/src/models.rs. All timestamps are UTC (RFC 3339).

/** Game used for adapter dispatch and partitioning local shop history. */
export type GameId = "poe2" | "poe1";

/** Local settings. The public account name includes its discriminator. */
export interface AppConfig {
  game: GameId;
  league: string;
  accountName: string;
  clientTxtPath: string | null;
  syncIntervalSecs: number;
  overlayEnabled: boolean;
  calibration: GridCalibration;
  currencyStyles: CurrencyStyle[];
  decayRules: DecayRule[];
}

/** Shop regions relative to the game client. Confirm the grid before drawing badges. */
export interface GridCalibration {
  grid: NormalizedRect;
  title: NormalizedRect;
  columns: number;
  rows: number;
  confirmed: boolean;
}

/** Top-left origin and extents as fractions of client width and height (0 to 1). */
export interface NormalizedRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Presentation for a trade currency ID, including a CSS hex badge color. */
export interface CurrencyStyle {
  currency: string;
  label: string;
  color: string;
}

/** Price reduction from the current ask after a threshold of unchanged hours. */
export interface DecayRule {
  afterHours: number;
  discountPercent: number;
  tier: StalenessTier;
}

/** One listing. Coordinates are zero-based cells and dimensions are cell counts. */
export interface ShopItem {
  itemId: string;
  listingId: string;
  tabName: string;
  x: number;
  y: number;
  width: number;
  height: number;
  name: string;
  typeLine: string;
  iconUrl: string | null;
  stackSize: number;
  price: PricePoint;
  indexedAt: string | null;
  firstSeenAt: string;
  lastSeenAt: string;
  lastPriceChangeAt: string;
  suggestion: PriceSuggestion | null;
}

/** A listing price in trade currency units at a UTC observation time. */
export interface PricePoint {
  amount: number;
  currency: string;
  observedAt: string;
}

/** Advisory price in the same currency as the listing. Never applied automatically. */
export interface PriceSuggestion {
  amount: number;
  currency: string;
  tier: StalenessTier;
  reason: string;
}

/** Age category of the current price. */
export type StalenessTier = "fresh" | "aging" | "stale" | "veryStale";

/** Grid dimensions for a named shop tab. */
export interface TabLayout {
  name: string;
  columns: number;
  rows: number;
}

/** Complete rendering input. Badge coordinates are relative to the active grid. */
export interface OverlayState {
  visibility: ShopVisibility;
  window: WindowRect | null;
  calibration: GridCalibration;
  activeTab: TabLayout | null;
  badges: OverlayItemBadge[];
  pendingCells: PendingCell[];
  sync: SyncStatus;
}

/** Compact listing projection for the overlay, anchored at the top-left cell. */
export interface OverlayItemBadge {
  itemId: string;
  x: number;
  y: number;
  width: number;
  height: number;
  price: PricePoint;
  tier: StalenessTier;
  suggestion: PriceSuggestion | null;
}

/** Occupied cell awaiting a matching trade listing. */
export interface PendingCell {
  x: number;
  y: number;
  detectedAt: string;
}

/** Current public trade sync state, including rate-limit or retry deadlines. */
export interface SyncStatus {
  inProgress: boolean;
  lastSuccessAt: string | null;
  nextAttemptAt: string | null;
  lastError: string | null;
  offline: boolean;
}

/** Passive detection result. Only visible permits shop badges. */
export type ShopVisibility = "unknown" | "hidden" | "visible";

/** Game client bounds in physical screen pixels. Secondary displays can have negative origins. */
export interface WindowRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Last known shop contents for one game, league and public account. */
export interface ShopSnapshot {
  game: GameId;
  league: string;
  accountName: string;
  capturedAt: string;
  tabs: TabLayout[];
  items: ShopItem[];
  sync: SyncStatus;
}
