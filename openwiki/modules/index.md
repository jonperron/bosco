# Files

- [Budget module - functional and data specification](budget.md) - Yearly budget per owned team. Allocations, open positions, licences, expenses, overview rules, routes under /api/modules/budget, validation, GDPR, handover.
- [Career module (Carrière) - functional and data specification](career.md) - The first business module, Career - 1:1s, objectives, training plan, shared career paths, plan builder and team training budget. Screens, data model, encryption choices, rules, deviations from the UI design and delivery slices after lot 7.
- [Surveys module - functional and data specification](surveys.md) - Anonymous team surveys answered through a tokenized link Bosco mails. Data model, manager routes under /api/modules/surveys, public routes under /api/public/modules/surveys, mail jobs, reminders, anonymity, GDPR, purge, tests.
- [Tasks module - functional and data specification](tasks.md) - A manager's own tasks and week calendar. Fields, routes under /api/modules/tasks, handover, GDPR export and erasure, purge hook, web screens, tests.
- [DORA module - functional and data specification](dora.md) - DORA delivery metrics per owned team, pushed by CI with per-team bearer tokens. Routes, validation, metric rules, GDPR.
- [Feeds module (Veille) - functional and data specification](feeds.md) - A manager's personal RSS, Atom and JSON feeds. Rules, routes under /api/modules/feeds, hourly refresh job, retention, GDPR export and erasure.
