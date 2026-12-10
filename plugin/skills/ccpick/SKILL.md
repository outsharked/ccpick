---
name: ccpick
description: Search the user's past coding-agent sessions (Claude Code and Codex, across every account and config directory) with the ccpick CLI. Use when the user asks to find, recall or resume an earlier conversation ("where did I fix the docker cache?", "what was I doing on the billing service last week?", "find the session where we discussed X", "summarise what I worked on yesterday"), or wants a resume command for one. Also to hide sessions they say are noise.
---

# Finding past sessions with ccpick

`ccpick` indexes every Claude Code and Codex session on this machine: all accounts, config
directories and (on Windows/WSL) both sides. Its non-interactive commands give you structured
data to search it. Each prints clean JSON or TSV on stdout, with warnings on stderr.

## Never run

- **Plain `ccpick` or `ccpick <words>`**: that starts the interactive picker, which takes over
  the terminal, and Enter there starts a real agent session.
- **`ccpick web`**: it starts a server that runs until killed.
- **`ccpick --update`** unless the user asks for it.

A search for a word that is also a command name (`list`, `export`, `show`, `sources`, `hide`,
`unhide`, `skill`, `web`) has to go after `--`: `ccpick list -- web`.

## Commands

| Command | Gives |
|---|---|
| `ccpick export [--since AGE\|DATE] [query…]` | JSON array, one session per line, most recently active first |
| `ccpick list [query…]` | TSV: last active, source, pid or `-`, id, project dir, title |
| `ccpick show <id> [--format json] [--max-chars N]` | One session's conversation (text only, no tool calls) |

`export` fields: `agent`, `id`, `title`, `project`, `branch`, `started`, `last_active`,
`messages`, `source` (the account), `resume_command` (paste-ready), `opening_prompt` (the
first user message, capped by `--head-chars`, default 300), `tail` (the end of the
conversation, role-labelled, capped by `--tail-chars`, default 700), `truncated`.

- `--since` takes an age (`36h`, `14d`, `2w`) or a date (`2026-09-01`). **It defaults to
  `14d`**, so to search further back say so: `--since 2025-01-01`.
- A query matches titles, project paths, branches and opening prompts (fuzzy), and also
  **conversation text** (exact substring, case-insensitive). Several words are one phrase; run
  separate searches for separate terms.
- `--head-chars 0 --tail-chars 0` drops the excerpts. That's the cheap way to scan many sessions.
- `show` takes an id or any unique prefix of one (8 characters is plenty).

## How to search

1. **Scan cheaply first.** For example:
   `ccpick export --since 30d --head-chars 0 --tail-chars 0 docker`
   With no idea of the date, use a wide `--since`. With no keyword, leave the query out and
   read titles and projects.
2. **Narrow down.** Try other likely words (a project, file, error message or library name), or
   rerun with the default excerpts so `opening_prompt` and `tail` show what each session was
   about and how it ended.
3. **Read the best one or two.** `ccpick show <id> --max-chars 400` gives the whole
   conversation with long messages capped; drop the cap for the part that matters. Use
   `--format json` to process it.
4. **Answer with:** the session's title, project, when it was last active, a line on what
   happened, and its `resume_command` so the user can paste it to pick up where they left off.
   Several candidates: list them, best first, with one line each.

For "what did I work on" questions, `ccpick export --since 1w` with the default excerpts is
already a summary of each session; group them by project.

## Hiding noise

When the user says sessions don't matter (abandoned experiments, one-off questions), hide them:
`ccpick hide <id>…`. Nothing is deleted. Hidden sessions drop out of the picker, `list`, `export`
and the web portal, and a hidden session comes back by itself if it's resumed. `ccpick list
--hidden` lists them, `ccpick unhide <id>…` brings one back, and `export --include-hidden`
searches them too. Only hide what the user asked you to hide.

## Not installed?

If `ccpick` isn't on PATH, tell the user and point them to https://github.com/outsharked/ccpick.
