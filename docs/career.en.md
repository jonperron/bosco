# Career module

The Career module keeps your 1:1s with the people you manage. Slice 1 is the
API only; the web screens come later.

## Enabling

Set `BOSCO_MODULES=career` (see [modules](modules.en.md)). Routes live under
`/api/modules/career/`, for signed-in managers. The install needs a master
key, and each manager needs their own key, because notes are encrypted.

## What it stores

Per 1:1 with a person: private notes, a shared summary, an agenda and action
items. Each field of each row is encrypted with the author's key, under its
own purpose, so a stored value cannot be swapped for another.

Routes: `GET`/`POST people/:personId/one-on-ones`, `GET`/`PATCH
one-on-ones/:id`, agenda (`POST one-on-ones/:id/agenda`, `PUT .../agenda/order`,
`DELETE .../agenda/:itemId`) and action items (`POST .../action-items`,
`PATCH .../action-items/:itemId`). The generated reference is
`apps/api/openapi.json`.

## Handover

When a person is handed over, the previous manager's 1:1s are archived and
become read-only. Their author keeps reading them. The successor reads them
only if 1:1 sharing is on for that person; the audit log then names the
successor as the reader. The list shows only the 1:1s the core would let
you open (`oneOnOne.canRead`).

A 1:1 is read-only when its author is not the person's current manager, or
it predates their current attachment. The module derives this from the core
on each read; the `person.handed-over` event only stamps `archived_at`.

## GDPR export

The export of a person includes the 1:1s the exporting manager can open,
decrypted. The others are left out.

## Error codes

Stable, untranslated codes in the response body `code`:

- `person_not_managed`, `one_on_one_not_found`, `item_not_found` (404);
- `one_on_one_read_only` (archived, or not yours), `agenda_changed` (the
  order must list every item once), `too_many_items`, `no_manager_key`,
  `one_on_one_unreadable` (stored data that does not open: moved or
  tampered) (409);
- `encryption_not_configured` (501).
