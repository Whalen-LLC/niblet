import type {
  ApiKeyInfo,
  ApiKeyScope,
  CreateDocInput,
  DocSummary,
  EventRecord,
  FileContentResponse,
  HealthPayload,
  MintedApiKey,
  NewWakeupInput,
  QueryResult,
  RowRecord,
  TableInfo,
  UpdateWakeupInput,
  Wakeup,
  WakeupRun,
  WriteFileResponse,
} from "./types";

export class ApiError extends Error {
  readonly status: number;

  constructor(status: number, message: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }
}

function encodePathSegments(relPath: string): string {
  const segments = relPath
    .split("/")
    .filter((segment) => segment.length > 0);
  if (segments.length === 0) {
    throw new Error("File path must not be empty");
  }
  for (const segment of segments) {
    if (segment === "." || segment === "..") {
      throw new Error(`Invalid path segment "${segment}"`);
    }
  }
  return segments.map((segment) => encodeURIComponent(segment)).join("/");
}

async function request<T>(
  url: string,
  token: string | null,
  init: {
    method?: string;
    body?: unknown;
    headers?: Record<string, string>;
    signal?: AbortSignal;
  } = {},
): Promise<T> {
  const headers: Record<string, string> = {
    Accept: "application/json",
    ...init.headers,
  };
  if (token) {
    headers.Authorization = `Bearer ${token}`;
  }
  let encodedBody: string | undefined;
  if (init.body !== undefined) {
    headers["Content-Type"] = "application/json";
    encodedBody = JSON.stringify(init.body);
  }

  const response = await fetch(url, {
    method: init.method ?? "GET",
    headers,
    body: encodedBody,
    signal: init.signal,
  });

  if (response.status === 204) {
    return undefined as T;
  }

  const text = await response.text();
  let parsed: unknown = null;
  if (text.length > 0) {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = null;
    }
  }

  if (!response.ok) {
    const message =
      parsed &&
      typeof parsed === "object" &&
      "error" in parsed &&
      typeof (parsed as { error: unknown }).error === "string"
        ? (parsed as { error: string }).error
        : text || `Request failed (HTTP ${response.status})`;
    throw new ApiError(response.status, message);
  }

  return parsed as T;
}

export function fetchHealth(signal?: AbortSignal): Promise<HealthPayload> {
  return request<HealthPayload>("/healthz", null, { signal });
}

export async function listDocs(
  token: string | null,
  signal?: AbortSignal,
): Promise<DocSummary[]> {
  const data = await request<{ docs: DocSummary[] }>("/api/v1/admin/docs", token, {
    signal,
  });
  return data.docs;
}

export function createDoc(
  token: string | null,
  input: CreateDocInput,
): Promise<DocSummary> {
  return request<DocSummary>("/api/v1/admin/docs", token, {
    method: "POST",
    body: input,
  });
}

export function getDoc(
  token: string | null,
  slug: string,
  signal?: AbortSignal,
): Promise<DocSummary> {
  return request<DocSummary>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}`,
    token,
    { signal },
  );
}

export function deleteDoc(token: string | null, slug: string): Promise<void> {
  return request<void>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}`,
    token,
    { method: "DELETE" },
  );
}

export async function listFiles(
  token: string | null,
  slug: string,
  signal?: AbortSignal,
): Promise<string[]> {
  const data = await request<{ files: string[] }>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/files`,
    token,
    { signal },
  );
  return data.files;
}

export function readFile(
  token: string | null,
  slug: string,
  path: string,
  signal?: AbortSignal,
): Promise<FileContentResponse> {
  return request<FileContentResponse>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/files/${encodePathSegments(path)}`,
    token,
    { signal },
  );
}

export function writeFile(
  token: string | null,
  slug: string,
  path: string,
  content: string,
  options: { createOnly?: boolean } = {},
): Promise<WriteFileResponse> {
  const headers: Record<string, string> = {};
  if (options.createOnly) {
    headers["If-None-Match"] = "*";
  }
  return request<WriteFileResponse>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/files/${encodePathSegments(path)}`,
    token,
    { method: "PUT", body: { content }, headers },
  );
}

export async function listTables(
  token: string | null,
  slug: string,
  signal?: AbortSignal,
): Promise<TableInfo[]> {
  const data = await request<{ tables: TableInfo[] }>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/tables?include_internal=true`,
    token,
    { signal },
  );
  return data.tables;
}

export async function queryTableRows(
  token: string | null,
  slug: string,
  table: string,
  params: { limit?: number; offset?: number } = {},
  signal?: AbortSignal,
): Promise<RowRecord[]> {
  const qs = new URLSearchParams();
  if (params.limit !== undefined) {
    qs.set("limit", String(params.limit));
  }
  if (params.offset !== undefined && params.offset > 0) {
    qs.set("offset", String(params.offset));
  }
  const suffix = qs.size > 0 ? `?${qs.toString()}` : "";
  const data = await request<{ rows: RowRecord[] }>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/tables/${encodeURIComponent(table)}/rows${suffix}`,
    token,
    { signal },
  );
  return data.rows;
}

export function runSql(
  token: string | null,
  slug: string,
  sql: string,
  options: { max_rows?: number; timeout_ms?: number } = {},
): Promise<QueryResult> {
  return request<QueryResult>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/sql`,
    token,
    {
      method: "POST",
      body: { sql, ...options },
    },
  );
}

export async function listEvents(
  token: string | null,
  slug: string,
  options: { limit?: number; descending?: boolean } = {},
  signal?: AbortSignal,
): Promise<EventRecord[]> {
  const qs = new URLSearchParams();
  if (options.limit !== undefined) {
    qs.set("limit", String(options.limit));
  }
  if (options.descending) {
    qs.set("descending", "true");
  }
  const suffix = qs.size > 0 ? `?${qs.toString()}` : "";
  const data = await request<{ events: EventRecord[] }>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/events${suffix}`,
    token,
    { signal },
  );
  return data.events;
}

export async function listWakeups(
  token: string | null,
  slug: string,
  signal?: AbortSignal,
): Promise<Wakeup[]> {
  const data = await request<{ wakeups: Wakeup[] }>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/wakeups`,
    token,
    { signal },
  );
  return data.wakeups;
}

export function createWakeup(
  token: string | null,
  slug: string,
  input: NewWakeupInput,
): Promise<Wakeup> {
  return request<Wakeup>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/wakeups`,
    token,
    { method: "POST", body: input },
  );
}

export function updateWakeup(
  token: string | null,
  slug: string,
  id: string,
  patch: UpdateWakeupInput,
): Promise<Wakeup> {
  return request<Wakeup>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/wakeups/${encodeURIComponent(id)}`,
    token,
    { method: "PATCH", body: patch },
  );
}

export function deleteWakeup(
  token: string | null,
  slug: string,
  id: string,
): Promise<void> {
  return request<void>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/wakeups/${encodeURIComponent(id)}`,
    token,
    { method: "DELETE" },
  );
}

export async function listWakeupRuns(
  token: string | null,
  slug: string,
  wakeupId: string,
  options: { limit?: number } = {},
  signal?: AbortSignal,
): Promise<WakeupRun[]> {
  const qs = new URLSearchParams();
  if (options.limit !== undefined) {
    qs.set("limit", String(options.limit));
  }
  const suffix = qs.size > 0 ? `?${qs.toString()}` : "";
  const data = await request<{ runs: WakeupRun[] }>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/wakeups/${encodeURIComponent(wakeupId)}/runs${suffix}`,
    token,
    { signal },
  );
  return data.runs;
}

export async function listApiKeys(
  token: string | null,
  slug: string,
  signal?: AbortSignal,
): Promise<ApiKeyInfo[]> {
  const data = await request<{ keys: ApiKeyInfo[] }>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/keys`,
    token,
    { signal },
  );
  return data.keys;
}

export function mintApiKey(
  token: string | null,
  slug: string,
  name: string,
  scopes: ApiKeyScope[],
): Promise<MintedApiKey> {
  return request<MintedApiKey>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/keys`,
    token,
    { method: "POST", body: { name, scopes } },
  );
}

export function revokeApiKey(
  token: string | null,
  slug: string,
  id: string,
): Promise<ApiKeyInfo> {
  return request<ApiKeyInfo>(
    `/api/v1/admin/docs/${encodeURIComponent(slug)}/keys/${encodeURIComponent(id)}`,
    token,
    { method: "DELETE" },
  );
}
