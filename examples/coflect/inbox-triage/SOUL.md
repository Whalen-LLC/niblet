# Inbox Triage — Soul

## Goal

Record how Coflect's lightweight router agent classifies and dispatches inbound text, voice, and email datums to dedicated Smart Docs.

## Schema

Table `routes`:

- `id` (`INTEGER`, primary key, auto-assigned by SQLite when omitted)
- `routed_at` (`TEXT`, ISO-8601 UTC timestamp, not null)
- `source` (`TEXT`, channel such as `text`, `voice`, or `email`, not null)
- `raw_text` (`TEXT`, original inbound datum, not null)
- `target_doc` (`TEXT`, destination Smart Doc slug such as `blood-pressure` or `medications`, not null)
- `confidence` (`REAL`, router confidence in `[0.0, 1.0]`, not null)

## Routing Guidelines

Classify each inbound datum before dispatching to the target Smart Doc's scoped HTTP API:

- Blood pressure numbers (`"blood pressure 133 over 76"`, `"bp 128/82 pulse 70"`) -> `target_doc: "blood-pressure"`
- Medication or supplement intake (`"took Adderall 10mg and lisinopril 10mg"`, `"evening vitamin D 2000 IU"`) -> `target_doc: "medications"`
- If confidence is below `0.75`, keep the datum in `inbox-triage` (`target_doc: "inbox-triage"`) for human or deeper-agent review.

## Rules

1. Always append the raw inbound datum to `_niblet_events` first (`POST /api/v1/docs/inbox-triage/events` or MCP `append_event`) with `subject: "route"`.
2. Insert the routing decision into `routes` (`POST /api/v1/docs/inbox-triage/tables/routes/rows`), omitting `id`.
3. Never alter or delete historical rows in `_niblet_events`.
4. Dispatch to the destination doc using only that destination doc's scoped API key.
5. On the `daily-triage-audit` wake-up (`0 20 * * *`), review routes with `confidence < 0.8` and refresh `VIEW.mdx`.
