export interface HealthPayload {
  status: string;
  service: string;
  version: string;
}

export interface DocSummary {
  id: string;
  slug: string;
  title: string;
  description: string;
  schema_version: number;
  created_at: string;
  updated_at: string;
}

export interface CreateDocInput {
  slug: string;
  title: string;
  description?: string;
}

export interface FileContentResponse {
  path: string;
  content: string;
}

export interface WriteFileResponse {
  path: string;
  bytes: number;
}

export interface ColumnInfo {
  name: string;
  col_type: string;
  nullable: boolean;
  primary_key: boolean;
  default_value: string | null;
}

export interface TableInfo {
  name: string;
  internal: boolean;
  columns: ColumnInfo[];
}

export type RowRecord = Record<string, unknown>;

export interface QueryResult {
  columns: string[];
  rows: unknown[][];
  truncated: boolean;
}

export interface EventRecord {
  id: string;
  captured_at: string;
  effective_at: string | null;
  source: string;
  subject: string;
  raw_text: string;
  payload: unknown;
  created_at: string;
}

export type ScheduleKind = "cron" | "dynamic";

export type WakeupRunStatus = "running" | "succeeded" | "failed" | "missed";

export interface Wakeup {
  id: string;
  name: string;
  schedule_kind: ScheduleKind;
  schedule: string | null;
  directive_text: string;
  enabled: boolean;
  last_run_at: string | null;
  next_run_at: string | null;
  max_retries: number;
  consecutive_failures: number;
  last_status: WakeupRunStatus | null;
  last_error: string | null;
  lease_until: string | null;
  metadata: unknown;
  created_at: string;
  updated_at: string;
}

export interface WakeupRun {
  id: string;
  wakeup_id: string;
  scheduled_for: string | null;
  attempt: number;
  status: WakeupRunStatus;
  started_at: string;
  finished_at: string | null;
  error: string | null;
  next_run_at_set: string | null;
}

export interface NewWakeupInput {
  name: string;
  schedule_kind: ScheduleKind;
  schedule?: string | null;
  directive_text: string;
  enabled: boolean;
  next_run_at?: string | null;
  max_retries?: number;
}

export interface UpdateWakeupInput {
  name?: string;
  schedule_kind?: ScheduleKind;
  schedule?: string | null;
  directive_text?: string;
  enabled?: boolean;
  next_run_at?: string | null;
  max_retries?: number;
}

export type ApiKeyScope = "read" | "write" | "sql" | "admin";

export interface ApiKeyInfo {
  id: string;
  name: string;
  key_prefix: string;
  scopes: ApiKeyScope[];
  created_at: string;
  revoked_at: string | null;
  last_used_at: string | null;
}

export interface MintedApiKey {
  key: ApiKeyInfo;
  token: string;
}
