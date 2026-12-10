# Hidden sessions — design

## Goal

Let the user take sessions they're sure they don't care about out of ccpick's list, so the
TUI, `list`, `export` (and with it an LLM reading the export) and the web portal stop showing
noise. Hidden, not deleted: nothing is removed from any agent's data.

## Why not delete

- Codex's data is off limits: no code path may write to another agent's data.
- Deleting a Claude transcript is irreversible, and the same session can be listed through
  several accounts that share a store.
- Hiding is agent-neutral, so it needs nothing from any provider.

## State

ccpick's first durable state that isn't a disposable cache. One JSON file, written only by
ccpick:

| Platform | Path |
|---|---|
| Linux | `$XDG_STATE_HOME/ccpick/hidden.json` (default `~/.local/state/ccpick/hidden.json`) |
| macOS | `~/Library/Application Support/ccpick/hidden.json` |
| Windows | `%LOCALAPPDATA%\ccpick\hidden.json` |

That is `dirs::state_dir()`, falling back to `dirs::data_local_dir()` where there is no state
dir. Not the config dir: `config.toml` is hand-edited (a program rewriting it would reformat it
and drop comments), config dirs are often kept in dotfiles repos, and on Windows the config dir
(`AppData\Roaming`) can roam between machines. Not the cache either: the cache is disposable
(`--no-cache`, deleting it is always safe), and this is a record of decisions.

```json
{"version":1,"hidden":[{"agent":"claude","id":"…","hidden_at":1765360000000}]}
```

- **Key:** `(agent, session id)`, the same pair `Catalog::find_by_id` uses. A session shared by
  several accounts is hidden in all of them.
- **`hidden_at`:** epoch ms when it was hidden.
- **Resurfacing:** a session is hidden only while its last activity is no later than
  `hidden_at`. Resume a hidden session and it comes back by itself; going back to it is proof it
  wasn't noise. (A session still running when hidden comes back as soon as it writes again.)
- **Writes:** read-modify-write on every change (re-read the file, apply the one change, write),
  so the TUI and a portal running at once don't lose each other's changes. Written atomically:
  a temp file in the same directory, then a rename.
- **Unreadable file:** a warning, and nothing is treated as hidden; ccpick never overwrites a
  file it couldn't parse (a hide then fails with an error rather than clobbering it).
- **No pruning.** An entry is ~80 bytes. Pruning entries whose session isn't in the catalog
  would forget a hide whenever a source is briefly missing (a stopped WSL distro, an unmounted
  drive), which is worse than a file that grows slowly.
- **Each environment keeps its own list.** On a Windows + WSL machine a session hidden from the
  WSL side still shows on the Windows side. Sharing one would mean writing across the boundary.

## Catalog

`Settings` gains `hidden_path: Option<PathBuf>` (`None` in tests unless a test sets it).
`Catalog::build` loads the list and sets `Session::hidden`. All sessions stay in the catalog;
each front end decides whether to show hidden ones.

## Front ends

- **TUI:** `^D` hides the selected session (status line says so and how to see hidden ones);
  `^T` switches to the hidden sessions, where `^D` unhides. The title counts hidden sessions.
- **CLI:** `ccpick hide <id>…` and `ccpick unhide <id>…` take ids or unique prefixes, like
  `show`. `list --hidden` lists only hidden sessions; `export --include-hidden` includes them.
  `show` still shows a hidden session asked for by id.
- **Web portal:** hidden sessions are left out of the list and search. Hiding from the page is
  left for later (it would be a `POST /api/hide` like `/api/focus`).
- `hide` and `unhide` are subcommands, so like `list` and `web` they win over the query
  positional: `ccpick -- hide` searches for "hide".

## Not now

- Rules in `config.toml` (hide everything under a scratch project, or sessions with fewer than N
  messages). Rules are configuration, not state, so they'd live there; wait to see whether
  hiding one at a time is enough.
- Hiding from the web page.
