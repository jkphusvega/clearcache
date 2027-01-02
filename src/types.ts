// Mirrors the serde output of src-tauri/src/core (scan/mod.rs, targets.rs, commands.rs).
// Change both sides together.

export type TargetKind = "user_home" | "drive";

export interface ScanTarget {
  id: string;
  kind: TargetKind;
  label: string;
  root_display: string;
  fs: string | null;
  total_bytes: number | null;
  free_bytes: number | null;
  removable: boolean;
}

export type AccountingState = "none" | "pending" | "done" | "cancelled" | "unverified" | "failed";
/** Why accounting failed (D16): the folder is gone or unreadable, or a folder below it is. */
export type AccountingFailure = "root_unreadable" | "subfolder_unreadable";
export type PhaseStatus = "running" | "complete" | "cancelled" | "not_needed";

export interface ExtBytes {
  ext: string;
  bytes: number;
}

export type Grade = "safe" | "likely_safe" | "user_data" | "unknown";
export type Action = "quarantine" | "official_tool" | "uninstall_app" | "explain_only";
export type VerdictSource = "safety" | "rule" | "none" | "ai";
export type Category = "clean_now" | "needs_review" | "official_tool" | "uninstall_app" | "do_not_touch";
export type NodeKind = "folder" | "file" | "rest" | "virtual";

/** protect.rs `Reason` (tag = "kind"). */
export type Reason =
  | { kind: "system" }
  | { kind: "quarantine" }
  | { kind: "app_folder" }
  | { kind: "credential_path" }
  | { kind: "credential_dir"; name: string }
  | { kind: "credential_file"; name: string }
  | { kind: "sync_root" }
  | { kind: "cloud_file" }
  | { kind: "reparse" }
  | { kind: "virtual_disk" }
  | { kind: "drive_root" }
  | { kind: "user_folder_root" }
  | { kind: "unresolved" }
  | { kind: "unreadable" };

/** protect.rs `Protection`: the item itself, or something inside it. */
export interface Protection {
  scope: "self" | "contains";
  reason: Reason;
}

export interface Protections {
  self: Reason[];
  contains: Reason[];
}

export interface Verdict {
  grade: Grade;
  action: Action;
  /** One line shown under the badge. */
  reason: string;
  source: VerdictSource;
  rule_id: string | null;
  protection: Protection | null;
  protections: Protections;
}

/** scan/tree.rs `Blocked` (tag = "kind"): why a row cannot be selected. */
export type Blocked =
  | { kind: "protected"; protection: Protection }
  | { kind: "protection_unresolved"; what: string }
  | { kind: "sync_detection_failed" }
  | { kind: "read_only_volume" }
  | { kind: "not_quarantine"; action: Action }
  | { kind: "contents_only" }
  | { kind: "small_items" }
  | { kind: "not_judged" }
  | { kind: "rules_unavailable" }
  | { kind: "repo_history" }
  /** Could not be opened right after the scan to record which object it is (M4 D5). */
  | { kind: "unidentified" }
  /** Moved to quarantine in this scan. */
  | { kind: "quarantined" }
  /** An installed app's install folder (M4b): removed with the app. */
  | { kind: "installed_app"; name: string }
  /** An installed app's install folder lies below (M4b). */
  | { kind: "contains_installed_app" };

export type BlockedGroup = "protected" | "sync_detection_failed" | "read_only" | "other";

export interface RuleGroup {
  id: number;
  rule_id: string;
  name: string;
  count: number;
  tree_bytes: number;
  /** Node ids, largest first. */
  members: number[];
  category: Category | null;
}

export interface CategoryTotal {
  category: Category;
  bytes: number;
  blocked: { group: BlockedGroup; bytes: number }[];
}

export interface Unresolved {
  what: string;
  everywhere: boolean;
}

export interface FlatNode {
  id: number;
  parent_id: number | null;
  path: string;
  name: string;
  /** null = not measured (e.g. "기타 Windows", ProgramData). */
  logical_bytes: number | null;
  files: number | null;
  exclusive_bytes: number | null;
  shared_bytes: number | null;
  unverified_files: number;
  /** Not confirmed (Q3, D16, D23); never part of `exclusive_bytes`, shown as a maximum. */
  unverified_bytes: number;
  /** Temp members gone since the scan (D23). */
  vanished_roots: number;
  accounting_failure: AccountingFailure | null;
  accounting: AccountingState;
  partial: boolean;
  skipped_descendants: number;
  top_exts: ExtBytes[];
  /** Unix seconds. */
  last_modified: number | null;
  tag: "system" | "system_apps" | null;
  is_file: boolean;
  is_link: boolean;
  in_sync_root: boolean;
  read_only_volume: boolean;
  kind: NodeKind;
  /** Size at scan time; never changed by accounting. The strip, shares and order use it (D6). */
  tree_bytes: number;
  /** false: a group member shown only in its group (1B). */
  in_tree: boolean;
  rule_id: string | null;
  group_id: number | null;
  verdict: Verdict | null;
  /** The column this row counts in; only end rows are summed (D15). */
  category: Category | null;
  /** null only for a judged row that can be selected. */
  blocked: Blocked | null;
  /** Rest and virtual rows: how many items they stand for. */
  item_count: number | null;
  /** A `.git` below this folder that the verdict did not see (Q3): where, relative to the row.
   * Never auto-checked or group-pressed; a press of its own goes through the strong warning. */
  repo_inside: string | null;
  /** An app data candidate's note (M4b). Absent on every other row. */
  app_link?: AppLink;
  /** A vendor folder's count of its products' notes (M4b). */
  app_vendor?: VendorSummary;
  /** What the AI said besides the verdict (M5). Absent on every row it did not judge. */
  ai?: AiNote;
  /** The cleanup card this row offers (M6, Rust `rules::Task`). Absent on most rows. */
  task?: Task;
}

/** M6: rows ClearCache does not clean itself, each with a how-to card (`lib/tasks.ts`). */
export type Task =
  | "windows_old"
  | "component_store"
  | "update_downloads"
  | "windows_temp"
  | "crash_dumps"
  | "hibernation"
  | "uninstall_app"
  | "virtual_disk";

/** The Settings pages a card can open (Rust `SettingsPage`, one fixed address each). */
export type SettingsPage = "storage" | "apps_features";

// ----- M4b: leftover app data (Rust `core/apps`) -----

export type AppSource =
  | "uninstall"
  | "programs"
  | "steam"
  | "epic"
  | "gog"
  | "ubisoft"
  | "store"
  | "shortcuts"
  | "package_managers"
  | "processes";

/** How reading one source went (tag = "kind", content = "why"). */
export type SourceState =
  | { kind: "ok" }
  | { kind: "absent" }
  | { kind: "failed"; why: string }
  | { kind: "partial"; why: string };

export interface SourceStatus {
  source: AppSource;
  state: SourceState;
  entries: number;
}

/** link.rs `AppLink` (tag = "state"). */
export type AppLink =
  | { state: "installed"; name: string; via: AppSource; running: boolean }
  | { state: "install_dir"; name: string; via: AppSource }
  | {
      state: "no_trace";
      /** Days nothing below changed; null when nothing is below. */
      unchanged_days: number | null;
      /** The sources that were read. */
      sources: AppSource[];
      unsupported_launchers: string[];
      save_files: number;
      save_example: string | null;
    }
  | { state: "unknown"; why: string };

export interface VendorSummary {
  units: number;
  no_trace: number;
  /** Of the units, "설치됨" (an install folder blocks the vendor instead). */
  installed: number;
  /** Save-like files in its "설치 흔적 없음" products. */
  save_files: number;
}

export interface AppsSummary {
  sources: SourceStatus[];
  unsupported_launchers: string[];
  dropped_paths: number;
  /** A core source not read: nothing is "설치 흔적 없음" in this scan. */
  core_gap: string | null;
  no_trace_count: number;
  no_trace_bytes: number;
}

export interface SourceResult {
  source: string;
  found: number;
  error: string | null;
}

export interface SyncRootDetection {
  sources: SourceResult[];
  roots: string[];
  partial_failure: boolean;
  all_failed: boolean;
}

export interface ScanSummary {
  /** The session's scan generation (eng review D4). */
  generation: number;
  target_id: string;
  target_kind: TargetKind;
  root_display: string;
  total_logical_bytes: number;
  files: number;
  elapsed_ms: number;
  accounting_ms: number | null;
  /** Time spent recording which object each selectable row is (M4 D5). */
  file_id_ms: number;
  accounting_status: PhaseStatus;
  skipped_count: number;
  cloud_only_files: number;
  drive_used_bytes: number | null;
  unaccounted_bytes: number | null;
  sync_root_detection: SyncRootDetection;
  /** The five columns with their blocked part (7D, D24). Empty without rules. */
  categories: CategoryTotal[];
  /** The built-in rules failed to load (2B). */
  rules_failed: string | null;
  protection_unresolved: Unresolved[];
  threshold_bytes: number;
  /** Absent when the scan reaches no app data folder (M4b). */
  apps?: AppsSummary;
  /** Rows [AI로 판정] would send now (M5 D6); absent when none. */
  ai_candidates?: number;
}

export interface Skipped {
  path: string;
  reason: string;
}

export interface ScanResult {
  summary: ScanSummary;
  nodes: FlatNode[];
  groups: RuleGroup[];
  skipped: Skipped[];
}

export interface ScanProgress {
  files: number;
  bytes: number;
  current: string;
  elapsed_ms: number;
  phase: "walk" | "accounting";
  done: boolean;
}

export interface AccountingUpdate {
  node_id: number;
  exclusive_bytes: number;
  shared_bytes: number;
  unverified_files: number;
  unverified_bytes: number;
  logical_bytes: number;
  vanished_roots: number;
  /** Set when accounting failed; the other numbers are then 0. */
  failure: AccountingFailure | null;
}

/** A row's selection state (T11, Rust `selection.rs`). */
export type RowState =
  | { kind: "waiting_m2" }
  | { kind: "queued"; position: number }
  | { kind: "running" }
  | { kind: "selected" }
  | { kind: "cancelled" }
  | { kind: "failed"; failure: AccountingFailure };

export type MemberBlock = { kind: "blocked"; blocked: Blocked } | { kind: "parent_selected" };

export interface GroupBlock {
  reason: MemberBlock;
  count: number;
}

export interface GroupView {
  id: number;
  check: "none" | "some" | "all";
  checked: number;
  calculating: number;
  selectable: number;
  blocked: GroupBlock[];
  /** Members a group press leaves out: a git repository is inside (Q3, "따로 확인 필요"). */
  review: number;
}

export interface TotalView {
  exclusive_bytes: number;
  unverified_bytes: number;
  selected: number;
  calculating: number;
  /** "recounting" = "합계 계산 중" (D21); the bytes are then a lower bound. */
  /** "failed": the recount could not read a selected folder (audit M-6); bytes are a lower bound. */
  status: "exact" | "recounting" | "cancelled" | "failed";
}

export interface SelectionView {
  /** Bumped by every view under Rust's lock; views can arrive out of order, keep the highest. */
  seq: number;
  rows: { id: number; state: RowState; auto: boolean }[];
  groups: GroupView[];
  total: TotalView;
  auto_notice: boolean;
}

/** Why `toggle_select` / `toggle_group` refused a press. */
export type Refusal =
  | { kind: "stale_generation" }
  | { kind: "no_scan" }
  | { kind: "no_such_row" }
  | { kind: "no_members" }
  | { kind: "blocked"; blocked: Blocked }
  | { kind: "parent_selected" }
  | { kind: "group_blocked"; reasons: GroupBlock[] }
  /** The screen showed the row in another state than it is now (audit M-2). */
  | { kind: "changed" }
  /** A quarantine, restore or purge job runs (M4 D6). */
  | { kind: "job_running" }
  /** Nothing a group press may check, but `count` members hold a git repository (Q3). */
  | { kind: "group_needs_review"; count: number };

/** Every event carries the scan generation it belongs to (eng review D4). */
export type ScanEvent = { generation: number } & (
  | ({ kind: "progress" } & ScanProgress)
  | ({ kind: "accounting" } & AccountingUpdate)
  | { kind: "accounting_done"; completed: boolean; accounting_ms: number }
  | ({ kind: "selection" } & SelectionView)
  | { kind: "verdicts"; updates: VerdictUpdate[]; categories: CategoryTotal[]; ai_candidates: number }
  | { kind: "ai_progress"; done: number; total: number }
  | ({ kind: "ai_done" } & AiDone)
);

// ----- M5: AI classifier (Rust `core/ai`) -----

export interface AiNote {
  name: string;
  restore_hint: string;
  confidence: number;
  /** Whole days since the verdict, when it came from the cache ("AI(기록, N일 전)"). */
  cached_days?: number;
}

export interface VerdictUpdate {
  id: number;
  verdict: Verdict;
  category: Category | null;
  ai: AiNote;
}

/** One folder as the AI sees it: exactly what is sent (D7, D8). */
export interface AiItem {
  id: string;
  path: string;
  size_bytes: number;
  files: number;
  top_exts: { ext: string; percent: number }[];
  /** YYYY-MM-DD, or empty. */
  last_modified: string;
  subfolders: string[];
}

export interface AiPreview {
  seq: number;
  model: string;
  items: AiItem[];
  batches: number;
}

export interface AiStatus {
  has_key: boolean;
  model: string;
  key_unreadable: boolean;
}

export interface AiDone {
  judged: number;
  missing: number;
  unreadable: number;
  /** Why the run stopped early, one fixed line. */
  error: string | null;
}

// ----- M4: quarantine, restore, purge (Rust `core/quarantine`, `commands.rs`) -----

/** protect.rs `Refusal`: the re-check right before an item moves (S3). */
export type ItemRefusal =
  | { kind: "protected"; protection: Protection }
  | { kind: "sync_detection_failed" }
  | { kind: "protection_unresolved"; what: string }
  | { kind: "missing" }
  | { kind: "changed" };

/** Why one item was not moved. */
export type Skip =
  | { kind: "blocked"; blocked: Blocked }
  | { kind: "refused"; refusal: ItemRefusal }
  | { kind: "outside"; why: string }
  | { kind: "changed"; what: string }
  | { kind: "other_volume" }
  | { kind: "app_running"; app: string }
  | { kind: "apps_unknown"; why: string }
  /** Leftover app data installed since the scan, or its lists not read again (M4b L7). */
  | { kind: "app_check"; why: string }
  | { kind: "recent" }
  | { kind: "in_use"; code: string }
  | { kind: "failed"; error: string }
  | { kind: "no_id" }
  | { kind: "bad_name" }
  | { kind: "cancelled" }
  | { kind: "stopped" };

export interface ItemResult {
  row: number;
  /** Shown only; commands never take it back. */
  path: string;
  outcome:
    | { kind: "moved"; entry_id: number; bytes: number; exclusive_bytes: number | null }
    | { kind: "skipped"; skip: Skip };
}

export interface QuarantineSummary {
  job: number;
  generation: number;
  items: ItemResult[];
  moved_rows: number[];
  /** "비우면 예상": the recorded exclusive bytes of what moved. */
  exclusive_bytes: number;
  /** Moved items without exclusive bytes (Temp members): a maximum. */
  unverified_bytes: number;
  stopped: string | null;
  cancelled: boolean;
}

export type EntryStatus = "moving" | "held" | "restoring" | "purging" | "partial" | "restored" | "deleted" | "missing" | "orphan";

export interface EntryView {
  id: number;
  original_path: string;
  item_name: string;
  is_dir: boolean;
  size_logical: number;
  size_exclusive: number | null;
  /** Unix seconds. */
  moved_at: number;
  status: EntryStatus;
  remaining_bytes: number | null;
  note: string | null;
}

export interface Receipt {
  id: number;
  at: number;
  entry_ids: number[];
  expected_bytes: number | null;
  /** The free-space difference, as measured; never corrected. */
  measured_bytes: number | null;
  failed_items: number;
  free_before: number | null;
  free_after: number | null;
  note: string | null;
}

/** `list_quarantine`. */
export interface Overview {
  /** Why nothing can be done (run as administrator, the records, the folder). */
  blocked: string | null;
  entries: EntryView[];
  receipts: Receipt[];
  taking_bytes: number;
  old_count: number;
  old_bytes: number;
}

export type PurgeSkip =
  | { kind: "not_found" }
  | { kind: "not_purgeable"; status: EntryStatus }
  | { kind: "gone" }
  | { kind: "failed"; error: string };

export type PurgeOutcome =
  | { kind: "deleted"; deleted: number }
  /** `remaining_bytes` is null when a folder that stayed could not be looked into. */
  | { kind: "partial"; deleted: number; failed: number; remaining_bytes: number | null; first_error: string | null }
  | { kind: "skipped"; why: PurgeSkip };

export interface PurgeReport {
  items: [number, PurgeOutcome][];
  receipt: Receipt | null;
}

export type How = "original" | "side_by_side" | "pick_location";

export interface Restored {
  entry_id: number;
  path: string;
  renamed: boolean;
}

export type RestoreError =
  | { kind: "refused"; why: string }
  | { kind: "not_found" }
  | { kind: "not_held"; status: EntryStatus }
  | { kind: "item_changed"; what: string }
  | { kind: "destination"; why: string; offer_pick: boolean }
  | { kind: "conflict"; name: string }
  | { kind: "cancelled" }
  | { kind: "in_use"; code: string }
  | { kind: "failed"; error: string };

/** Sent on the channel of the command that started a job. */
export type JobEvent = { job: number } & (
  | { kind: "item"; done: number; result: ItemResult }
  | { kind: "purge"; entry_id: number; deleted: number; items_left: number }
);
