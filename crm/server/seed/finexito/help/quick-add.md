+++
kind = "page"
title = "Quick add"
summary = "Add a task, its project, section, labels and priority in one line."
+++
Quick add reads a few markers out of what you type and keeps the rest as the task.

- `#name` — the project with that name (the first one only), or else a label. Names match ignoring case; the longest match wins.
- `/name` — a section of the chosen project (or of the Inbox); a new one is created if there is none.
- `p1` to `p4` — the priority: p1 is the most urgent, p4 none.
- `\word` — keeps a marker as plain text, so `\#1` stays “#1”.

## Examples

```
Call Ana about the flat #Home p1
Draft the talk #Work /Ideas #writing
Buy milk
```

Opened from a project, section, task or label, quick add starts there.
