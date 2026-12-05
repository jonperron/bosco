# Surveys module

The Surveys module sends anonymous team surveys. Each person you ask gets a
link by mail and answers on a page outside the app. Only the manager who wrote
a survey sees it and its results.

## Enabling

Set `BOSCO_MODULES=...,surveys` (see [modules](modules.en.md)) and the mail
settings `SMTP_URL` and `SMTP_FROM`: the server refuses to start without them.
The "Surveys" sidebar link (page `#surveys`) shows only when the module is on.

## Screens

- List of your surveys, with their state (draft, open, closed).
- Draft form: title, language (French or English: the mail and the answer
  page), an optional last day, 1 to 20 questions and the recipients. A
  question is a scale from 1 to 5, one choice among 2 to 6 options, or free
  text. Recipients are people you manage, picked one by one or by adding all
  the members of a team.
- Open: needs 3 recipients or more, otherwise the screen shows the refusal.
  Close and delete are available too; deleting removes the answers.
- Detail: counts of links sent, answered and missing. Results show per
  question the distribution of answers, the mean for scales and the free
  texts in random order. They appear only from 3 answers, and per question
  only from 3 answers to that question.
- "Send a reminder": mails a new link to those who have not answered, at most
  once every 24 hours. The screen says when the next one is possible. The new
  link replaces the older one, which stops working.
- Home page, "Needs your attention": an open survey with missing answers
  appears there, in the 1:1 card when career is on, on its own card otherwise.

## The answer page

`/s#<token>` is outside the app: no sign-in, no other screen.

- The token is read from the link fragment, removed from the address bar at
  once, and sent only in request bodies, never in a path or query string.
- The page speaks the survey's language.
- An unknown, used, expired or closed link shows the same "this link does not
  work" page.
- One final answer; any question may be left out.
- The browser's own global history still keeps the link first opened, so open
  it on your own device. A link works once, and only until the survey closes.

Silent Google re-sign-in never runs on `/s`, and a link token is never stored
as the section to return to (see [authentication](authentication.en.md)).

## Anonymity

An answer is stored with no recipient and no date. The app cannot link an
answer to a person; someone with direct database access still could, since the
answer and the used link are written together. Specification:
`openwiki/modules/surveys.md`.
