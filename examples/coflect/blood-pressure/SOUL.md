# Blood Pressure — Soul

## Goal

Track blood pressure readings captured from text, voice, and email notes so trends and missing check-ins are immediately visible.

## Schema

Table `readings`:

- `id` (`INTEGER`, primary key, auto-assigned by SQLite when omitted)
- `recorded_at` (`TEXT`, ISO-8601 UTC timestamp, not null)
- `systolic` (`INTEGER`, mmHg, not null)
- `diastolic` (`INTEGER`, mmHg, not null)
- `pulse` (`INTEGER`, bpm, nullable)
- `notes` (`TEXT`, nullable)

## Parsing Inbound Datums

Extract systolic, diastolic, and optional pulse values from natural-language notes:

- `"blood pressure 133 over 76"` -> `systolic: 133`, `diastolic: 76`, `pulse: null`
- `"bp 128/82 pulse 70"` -> `systolic: 128`, `diastolic: 82`, `pulse: 70`
- Preserve any surrounding context (posture, arm, symptoms, or time of day) in `notes`.
- When a timestamp is omitted in the message, use the event capture timestamp for `recorded_at`.

## Rules

1. Always append the raw inbound datum to `_niblet_events` first (`POST /api/v1/docs/blood-pressure/events` or MCP `append_event`) with `subject: "reading"`.
2. Insert the parsed structured row into `readings` (`POST /api/v1/docs/blood-pressure/tables/readings/rows`), omitting `id`.
3. Never alter or delete historical rows in `_niblet_events`.
4. Flag readings with systolic >= 140 or diastolic >= 90 in `notes` and in `VIEW.mdx`.
5. On the `weekly-bp-check` wake-up (`0 9 * * 1`), query `readings` via `read_sql` and ping the user if no reading has been logged in the last 7 days.
