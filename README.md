# redact

`redact` is a text-based file manager inspired by dired/oil workflows.
It opens a directory as a text buffer in your editor and applies filesystem changes each time you save.
The buffer is refreshed in-place in the same editor session.
Each process uses one stable instance buffer path: `/tmp/redact/buffer-<instance-id>.redact`.
Operation logs for that buffer are written to `/tmp/redact/buffer-<instance-id>.log` and are not auto-displayed in the editor.
By default, the icon column uses Nerd Font glyphs. Use `--ascii-icons` to force plain ASCII tags.

Read logs from another terminal:

```bash
./target/debug/redact logs <buffer-id>
./target/debug/redact logs --follow <buffer-id>
```

`<buffer-id>` can be:
1. The raw id (for example `75712-1771689233338576000`)
2. The full buffer filename (`buffer-75712-1771689233338576000.redact`)
3. The full log filename (`buffer-75712-1771689233338576000.log`)

## Install / Build

```bash
cargo build
```

## Usage

```bash
redact [PATH]
redact [PATH] --editor "nvim"
redact [PATH] --show-hidden
redact [PATH] --ascii-icons
redact logs <buffer-id>
redact logs --follow <buffer-id>
redact stash show
redact stash clear
```

Editor precedence:
1. `--editor`
2. `REDACT_EDITOR`
3. `EDITOR`
4. `vi`

## Vim/Neovim auto-reload

Redact updates the buffer file externally after each save/apply cycle.
For Vim/Neovim, enable auto-reload with `autoread` and periodic `checktime`.

Current session (quick fix):

```vim
:set autoread
:autocmd FocusGained,BufEnter,CursorHold,CursorHoldI /tmp/redact/buffer-*.redact if mode() != 'c' | checktime | endif
```

Persistent config (`init.vim` / `.vimrc`):

```vim
set autoread

augroup RedactAutoReload
  autocmd!
  autocmd FocusGained,BufEnter,CursorHold,CursorHoldI /tmp/redact/buffer-*.redact if mode() != 'c' | checktime | endif
augroup END
```

If Vim still warns about file changes, run `:checktime` manually to force a reload check.

Launch-time alternative (no config changes):

```bash
./target/debug/redact . --editor "nvim -c 'set autoread' -c 'autocmd FocusGained,BufEnter,CursorHold,CursorHoldI /tmp/redact/buffer-*.redact if mode() != \"c\" | checktime | endif'"
```

Or via environment variable:

```bash
export REDACT_EDITOR="nvim -c 'set autoread' -c 'autocmd FocusGained,BufEnter,CursorHold,CursorHoldI /tmp/redact/buffer-*.redact if mode() != \"c\" | checktime | endif'"
./target/debug/redact .
```

## Buffer model

Example:

```text
# REDACT v1
# ============================================================
# cwd       : /abs/path
# entries   : 2
#
# commands:
#   c <existing-entry> # id:...    copy entry to clipboard
#   d <existing-entry> # id:...    move entry to clipboard (remove source)
#   cd <existing-dir-path>          navigate to directory and ignore other edits on this save
#   p                              paste next clipboard item using original name
#   p <name>                       paste next clipboard item using custom name
#   <new-name>                     create file
#   <new-dir>/                     create directory
#
# notes:
#   - keep existing lines unless using `d `
#   - `../` is navigation-only and ignored by apply
# ============================================================
../
# cwd: /abs/path
# name                        | icon | size | modified     | # id
docs/                         | 󰉋    | 4096 | Feb 21 12:00 | # id:2c55e901
notes.txt                     | 󰈙    |   12 | Feb 21 11:58 | # id:9f12ab3d
main.rs                       |     |  131 | Feb 21 11:59 | # id:1f22aa10
```

Rules:
1. Prefix `d ` on an existing line to move it to clipboard and remove it from the source directory.
2. Prefix `c ` on existing line to copy to clipboard.
3. Use `p` on a new line to paste next clipboard item with original name.
4. Use `p <name>` on a new line to paste and rename.
5. Add a plain new line to create a new file/dir.
6. End line with `/` to create a directory.
7. `../` is a navigation hint and ignored during apply.
8. Removing an existing line without `d ` is a validation error.
9. Paste name collisions are resolved by adding `_cpy` before extension.
10. To navigate into a directory after save, insert an empty line directly below that directory entry.
11. To navigate to parent directory after save, insert an empty line directly below `../`.
12. Directory entries are listed before regular files.
13. Icon column is inferred from entry kind and common filetypes (Nerd Font by default, ASCII via `--ascii-icons`).
14. If a new line starts with `cd <path>` and path is an existing directory, all other edits are ignored for that save and redact navigates there (`~` and `~/...` are supported).

## Clipboard

Global stash path:
`/tmp/redact/mv`

Only the latest copy/cut batch is kept.
