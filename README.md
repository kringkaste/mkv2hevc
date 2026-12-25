# mkv2hevc

TUI (Rust + ratatui) for batch-converting MakeMKV DVD rips to H.265.

- Browse the file system and collect MKVs into a job **in the order you want**
- Detect the scan type of every file with **idet samples** (progressive / interlaced TFF/BFF / telecined) and override it by hand
- One **encoding profile** per scan type (TOML, editable in the TUI), e.g. deinterlacing with `bwdif` or inverse telecine with `fieldmatch,decimate`
- Target directory and **naming template** with live preview and conflict check
- Sequential batch with progress, fps, speed, ETA and ffmpeg log
- Video → H.265, **all audio and subtitle tracks, chapters and attachments are copied**
- Output goes to a `.part` file first and is renamed on success; existing targets are skipped
- The job state is saved, so an aborted batch can be resumed on the next start
- User interface in English and German

## Development (NixOS)

```sh
nix-shell                 # rustc, cargo, clippy, rust-analyzer, ffmpeg-full, tmux
cargo test
cargo run -- /path/to/the/rips
```

## Nix package

`package.nix` builds the program, runs the tests and bundles the matching `ffmpeg` from nixpkgs.

```sh
nix-build && ./result/bin/mkv2hevc      # build and run locally
```

On a NixOS server, in `configuration.nix`:

```nix
environment.systemPackages = [
  (pkgs.callPackage /path/to/mkv2hevc/package.nix { })
];
```

## Static binary (for machines without Nix)

```sh
nix-shell --run ./scripts/build-static.sh   # → dist/mkv2hevc (static-pie, glibc crt-static)
scp dist/mkv2hevc server:~/bin/
```

Runs on any x86_64 Linux without Nix store dependencies. `ffmpeg`/`ffprobe` (with libx265) must be in the `PATH`,
and `HOME` must be set (always the case with SSH/tmux).

## Running on a server

```sh
tmux new -s hevc mkv2hevc /srv/archive/makemkv
```

Start it inside tmux/screen so the batch survives an SSH disconnect (`Ctrl+B d` to detach, `tmux attach -t hevc` to
return). The Nix package bundles ffmpeg; for the static binary, ffmpeg and ffprobe (with libx265) must be in the `PATH`
or be configured under `[tools]`.

## Workflow and keys

| Screen | Keys |
|---|---|
| **1 Select** | `←/→` directory, `Space` add file, `a` all MKVs of the directory, `g` go to path, `f` show other files too, `.` hidden files, `s` add season break, `Tab` job list: `K/J` or `Shift+↑/↓` move (breaks too), `s` break after the selected entry, `d` remove, `D` clear · `n` next |
| **2 Analyze** | `t` cycle the type of the file (auto → progressive → TFF → BFF → telecined), `T` apply the type to all, `r` analyze again · `n` next. `?` after the detected type means ambiguous, `≠` means different from the rest of the directory – please check. |
| **3 Target** | `↑/↓/Tab` field, `Enter` on the target directory opens the directory picker (`Space` choose selected / `s` choose current, `c` new directory), `F2` or `Ctrl+F` switches between series and movie mode · `F10` or `Ctrl+G` start |
| **Profiles** | `p` (or `Ctrl+P` on the target screen): `Enter` edit value, `a` value for all profiles, `Ctrl+S` save to the config |
| **4 Run** | `s` skip the current file, `q`/`Esc` abort the batch, `Ctrl+C` abort and quit |

## Naming

Template placeholders: `{title}`, `{season}`, `{index}` (episode), `{src}` (source file name without extension).
Pad numbers to two digits with `:02`. `.mkv` is appended.

`{title} - S{season:02}E{index:02}` → `Series - S01E05.mkv`

**Several seasons in one job:** put season breaks (`s`) between the files. The first season starts at *First season* /
*First episode*, every break increments the season and restarts at episode 1.
Example with first season 1 and first episode 7: `S01E07, S01E08 | S02E01, S02E02 | S03E01 …`

**Subdirectories:** a `/` in the template creates subdirectories in the target directory. A `/` inside values (e.g. the
title "AC/DC") is replaced instead; empty path components and `..` are not allowed.

`Season {season:02}/{title} - S{season:02}E{index:02}` → `Season 01/Series - S01E05.mkv`

Placeholders only work in the template. If the target directory contains one, the app shows a message and does not start.

**Movie mode:** `F2` (or `Ctrl+F`) on the target screen. Every file has its own title instead of season and episode:
select it in the list, press `Enter` and type the title (empty = back to the suggestion). The suggestion is the file
name or, for MakeMKV codes like `A1_t00`, the directory name. Season breaks are ignored. The default template is
`movie_template = "{title}/{title}"` in `[naming]` → `The Sting (1973)/The Sting (1973).mkv`

## Notifications

`[notify]` in the config takes a shell command that runs

- when the job has finished (summary), and
- immediately when a single file fails (`on_failure = true`, can be turned off).

A manual abort sends nothing. The data is passed as `MKV2HEVC_*` environment variables (listed in
`config.example.toml`), e.g. `MKV2HEVC_TITLE` (subject, ASCII only) and `MKV2HEVC_BODY` (text).

```toml
[notify]
# ntfy – push to your phone
command = 'curl -fsS -m 20 -H "Title: $MKV2HEVC_TITLE" -H "Tags: $MKV2HEVC_STATUS" -d "$MKV2HEVC_BODY" https://ntfy.sh/MY-SECRET-TOPIC'
# or e-mail via sendmail (msmtp, postfix …)
# command = 'printf "To: %s\nSubject: %s\nContent-Type: text/plain; charset=UTF-8\n\n%s\n" "me@example.org" "$MKV2HEVC_TITLE" "$MKV2HEVC_BODY" | sendmail -t'
on_failure = true
bell = true
```

Check the setup with `mkv2hevc --test-notify`: it sends one sample each for "file failed" and "job finished" and shows
errors of the command. The command may run for at most 30 seconds; if it fails, the log panel says so and the job itself
is not affected.

`bell = true` also rings the terminal bell: tmux flags the window in the status line.

## Language

The user interface is available in English and German. It follows the system locale (`LC_ALL`, `LC_MESSAGES`, `LANG`);
set `language = "en"` or `"de"` at the top of `config.toml` (before the first `[section]`) to override it.
The texts live in `locales/*.toml` and are embedded in the program.

## Files

| Path | Content |
|---|---|
| `~/.config/mkv2hevc/config.toml` | configuration (see `config.example.toml`) |
| `~/.local/state/mkv2hevc/jobs/*.json` | jobs including their state (for resuming) |
| `~/.local/state/mkv2hevc/logs/<job>/NNN-<file>.log` | ffmpeg output per file including the command line |

## Scan type detection

1. `ffmpeg -vf idet` checks **5 samples of 400 frames each** at 10, 30, 50, 70 and 90 % of the runtime (short files: one
   contiguous sample). Positions with less than 30 % determined frames (dark or still scenes) do not count.
2. ~29.97 fps and > 25 % repeated fields → **telecined** (3:2 pulldown, profile `telecined`).
3. > 20 % interlaced frames with a clearly dominant field order (≥ 80 % TFF or BFF) → **interlaced**.
4. Otherwise → **progressive**.

ffprobe `field_order` only decides the type if idet fails – progressive PAL DVDs are often flagged "top first".

- `?` = uncertain: the samples contradict each other (mixed material), too few are usable, or the field order is
  ambiguous. The details show the reason and the result of every sample.
  Exception: if only one sample differs, less than 50 % of its frames are affected and its field order contradicts
  `field_order`, it counts as a false alarm. The `?` is dropped and the details mention it.
- `≠` = the type differs from the majority of the files in the same directory (from 3 files on).

All thresholds are in `[analysis]` in the config.

## License

[MIT](LICENSE)
