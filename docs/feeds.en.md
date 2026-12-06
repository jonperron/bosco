# Feeds module (Veille)

The Feeds module follows the RSS, Atom and JSON feeds you choose, and lists
their latest items in one place. Feeds are personal: only the manager who added
a feed sees it and its items. It holds public content, no data about the people
you manage.

## Enabling

Set `BOSCO_MODULES=...,feeds` (see [modules](modules.en.md)). Routes live under
`/api/modules/feeds/`, for signed-in managers. Rights: `jobs` (the hourly
refresh) and `fetch` (the guarded outbound fetch of the core).

## Feeds

- Add a feed with its address (`POST feeds {url}`). A malformed address, one
  that is not http(s), that carries credentials or that exceeds 2000
  characters is refused with 400 (request validation, before any fetch). A
  URL fragment (`#...`) is dropped before the address is stored, so it does
  not make a second feed.
- A well-formed address is then fetched at once, so a bad feed is refused on
  the spot with 422 and a `code`: `invalid_url`, `forbidden_address`,
  `insecure_redirect`, `too_many_redirects`, `too_large`, `timeout`,
  `http_status` (with `status`), `network` or `not_a_feed`.
- 409 `feed_exists` when you already follow that address; 409 `too_many_feeds`
  beyond 50 feeds.
- `PATCH feeds/{id}` takes `title` and `paused`; resuming a feed refreshes it
  at once. `DELETE feeds/{id}` removes the feed and its items.
- `POST feeds/{id}/refresh` refreshes now (202). Once a minute per feed: else
  429 `refresh_too_soon` with `Retry-After`. A paused feed answers 409
  `feed_paused`.
- Another manager's feed answers 404 `feed_not_found`.

## Items

- `GET items?feed=&unread=` lists the 500 newest. `POST items/read` with `{ids}`
  or `{feed}` marks items read and answers `{marked}`.
- An item is identified by its `guid`, else its link. Text is plain (HTML
  stripped; summary at most 2000 characters). The link is kept only if it is
  http or https.
- A feed keeps its 200 newest items; entries older than 90 days are not stored.

## Refresh

An hourly job refreshes each feed, with a conditional request (ETag,
Last-Modified) so an unchanged feed costs little. After 24 failures in a row
the feed is paused and shows its last error `code`; resume it to try again.
Each refresh deletes read items older than 90 days.

## Retention and GDPR

- Purge: `MODULE_RETENTION_DAYS=feeds:<days>` deletes read items older than
  that many days, never younger than 90 days.
- A manager's export of themselves has `modules.feeds = {feeds: [{url,
title}]}`, without items. Erasing a manager deletes their feeds and items.
- Nothing about the people you manage, so no handover.
- Storage is plain text: the content is public.

## Page

Open `#feeds` (the "Feeds" sidebar entry, only when the `feeds` module is
enabled; otherwise the address falls back to the day view).

- To read: unread items, newest first, with a feed filter. Mark one item read,
  or all of a feed (all the items shown when no feed is picked). An item's link
  opens the source site in a new tab, and only http(s) links are shown. The
  summary is plain text.
- Your feeds: follow a feed by its address (the API fetches it once; each
  error code has its own message: invalid address, private or local address
  refused, https to http redirect, too many redirects, too large, timeout,
  HTTP error with its status, unreachable, not a feed, already followed,
  maximum reached). Rename, pause or resume, refresh now (at most once a minute
  per feed), and delete after a confirmation. Each feed shows its last fetch
  error.
- Home: a "Needs your attention: feeds" card shows the unread count and links
  to the page.
