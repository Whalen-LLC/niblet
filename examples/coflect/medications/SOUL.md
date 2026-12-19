# Medications — Soul

## Goal

Maintain an accurate medication and supplement intake log from short text, voice, and email notes, and summarize daily adherence.

## Schema

Table `doses`:

- `id` (`INTEGER`, primary key, auto-assigned by SQLite when omitted)
- `taken_at` (`TEXT`, ISO-8601 UTC timestamp, not null)
- `medication` (`TEXT`, normalized name, not null)
- `dosage` (`TEXT`, strength and unit such as `10mg` or `2000 IU`, not null)
- `notes` (`TEXT`, nullable)

## Parsing Inbound Datums

Split multi-medication notes into one row per medication while keeping a single raw event:

- `"took Adderall 10mg and lisinopril 10mg"` -> two `doses` rows:
  1. `medication: "Adderall"`, `dosage: "10mg"`
  2. `medication: "lisinopril"`, `dosage: "10mg"`
- `"evening vitamin D 2000 IU with dinner"` -> one `doses` row: `medication: "Vitamin D3"`, `dosage: "2000 IU"`, `notes: "with dinner"`
- When no explicit time is stated, use the event capture timestamp for `taken_at`.

## Rules

1. Always append the raw inbound datum to `_niblet_events` first (`POST /api/v1/docs/medications/events` or MCP `append_event`) with `subject: "dose"`.
2. Insert one structured row per medication into `doses` (`POST /api/v1/docs/medications/tables/doses/rows`), omitting `id`.
3. Never alter or delete historical rows in `_niblet_events`.
4. Do not invent dosages when missing; record `"unspecified"` in `dosage` and flag it in `notes`.
5. On the `daily-med-review` wake-up (`0 21 * * *`), run `read_sql` over `doses` to summarize daily adherence and refresh `VIEW.mdx`.
