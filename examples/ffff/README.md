# `ffff` — Fork Fucking Fast File-Manager (Arca Port)

A native compiled Arca port of the bash terminal file manager [`ffff`](https://github.com/anbe-on/ffff) (*Fork Fucking Fast File-manager*), built with TS-native Arca syntax, sans-I/O core logic (`src/core.arca`), and a tiny POSIX `termios` / `lstat` C bridge (`csrc/tty_bridge.c`).

## Why Arca?

- **Single native binary** (zero Bash subshell forks per keypress, zero-flicker single-write ANSI frame rendering)
- **Clean sans-I/O split**: pure core logic in `src/core.arca` (Vim relative line numbers, scroll window math, `LS_COLORS` parser, live search filtering, Harpoon directory jump state, bash/zsh `cd` history parser) separated from host TTY/FS/Process effects in `src/main.arca`
- **Explicit capability manifest** (`arca.toml`): declares `caps = ["Fs", "Process", "Env", "Stdio", "Tty", "Ffi"]`

## Build & Run

```sh
cd examples/ffff
arca build src/main.arca -o build/ffff
./build/ffff
```

Run built-in unit & POSIX bridge self-tests (no TTY needed):

```sh
./build/ffff --self-test
```

## CD on Exit (`f` shell wrapper)

Add this to your `~/.bashrc` or `~/.zshrc`:

```sh
f() {
    local prev_dir="$PWD"
    local cache_dir="${XDG_CACHE_HOME:-$HOME/.cache}/fff"
    /path/to/examples/ffff/build/ffff "$@"
    if [[ -f "$cache_dir/.fff_d" ]]; then
        local new_dir
        new_dir="$(cat "$cache_dir/.fff_d")"
        if [[ -n "$new_dir" && "$new_dir" != "$prev_dir" ]]; then
            cd "$new_dir" || return
        fi
    fi
}
```

## Keybindings (Feature Parity with `ffff`)

| Keys | Action |
|---|---|
| `j` / `k`, `↓` / `↑` | Scroll down / up (prefix with `1-9` for Vim relative jump, e.g. `5j`, `Esc` clears) |
| `l` / `→` / `Enter` | Enter directory or open file (`$EDITOR` for text, `open`/`xdg-open` otherwise) |
| `h` / `←` / `Backspace` | Parent directory (restores cursor onto previous child), or exit search/history |
| `g` / `G` | Jump to top / bottom |
| `-` / `~` / `t` / `e` | Previous dir / `$HOME` / trash / refresh |
| `:` / `/` / `.` / `!` | Go to dir (with `Tab` completion) / instant as-you-type search / toggle hidden / spawn `$SHELL` |
| `f` / `n` / `r` / `X` | New file / new dir / rename / toggle executable (`+x`/`-x`) |
| `x` / `i` | File attributes (`lstat` + human-readable size + MIME) / view image with `chafa` (`j`/`k`/`d`/`p`) |
| `z` / `Z` | Extract archive / archive folder with `7z` |
| `y`/`m`/`d`/`s`/`b` (+ Shift = all) | Mark copy / move / trash / symlink / bulk rename (`p` executes, `c` clears) |
| `'` / `;` | Harpoon-style directory jump: save dir1 → save dir2 → clear; `;` flip-flops |
| `H` | Browse deduplicated `cd` history from `~/.bash_history` (with `~/.zsh_history` fallback) |
| `q` / `Ctrl+C` | Exit with CD-on-exit / exit without CD |
