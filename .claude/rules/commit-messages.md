description: "Use when generating git commit messages, for every commit in bosco. Covers conventional commit format and the attribution trailer."
---
# Commit messages

- **Language: English only** — use English for all commit messages, even when the plan or docs are in French.
- Conventional Commits: `type(scope): summary`
- Types: feat, fix, chore, refactor, test, docs
- Subject line: lowercase, imperative, no period, max 72 chars
- Blank line between subject and body

# Body structure

- Bullet list with `- Feature name:` followed by a concise description
- Wrap lines at 72 characters; indent continuation lines with 2 spaces
- Focus on what and why, not how

# New workspaces or modules section

- When the change adds whole new files or a new workspace, end with a
  `New modules:` section

# Attribution trailer

- End every commit with the attribution lines the harness gives for the
  session (today: `Co-Authored-By: Claude <model> <noreply@anthropic.com>`),
  and end PR bodies with the footer it gives. Do not invent other
  attribution lines.
