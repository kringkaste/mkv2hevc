# mkv2hevc

TUI (Rust + ratatui) zum Konvertieren von MakeMKV-DVD-Rips nach H.265 im Batch.

- Dateisystem durchsuchen und MKVs **in der gewünschten Reihenfolge** zu einem Auftrag zusammenstellen
- Scan-Typ jeder Datei per **idet-Stichproben** erkennen (progressiv / interlaced TFF/BFF / telecined) und manuell übersteuern
- Pro Scan-Typ ein **Encoding-Profil** (TOML, in der TUI editierbar): z.B. Deinterlacing mit `bwdif` oder Inverse Telecine mit `fieldmatch,decimate`
- Zielverzeichnis und **Benennungs-Template** mit Live-Vorschau und Konfliktanzeige
- Sequenzieller Batch mit Fortschritt, fps, Speed, ETA und ffmpeg-Log
- Video → H.265, **alle Audio- und Untertitelspuren, Kapitel und Anhänge werden kopiert**
- Ausgabe zuerst als `.part`, Umbenennung erst bei Erfolg; vorhandene Ziele werden übersprungen
- Auftragsstatus wird gesichert → abgebrochene Batches lassen sich beim nächsten Start fortsetzen

## Entwicklung (NixOS)

```sh
nix-shell                 # rustc, cargo, clippy, rust-analyzer, ffmpeg-full, tmux
cargo test
cargo run -- /pfad/zu/den/rips
```

## Nix-Paket

`package.nix` baut das Programm, führt die Tests aus und bindet das passende `ffmpeg` aus nixpkgs fest ein.

```sh
nix-build && ./result/bin/mkv2hevc      # lokal bauen und starten
```

Auf einem NixOS-Server in der `configuration.nix`:

```nix
environment.systemPackages = [
  (pkgs.callPackage /pfad/zu/mkv2hevc/package.nix { })
];
```

## Statisches Binary (für Rechner ohne Nix)

```sh
nix-shell --run ./scripts/build-static.sh   # → dist/mkv2hevc (static-pie, glibc crt-static)
scp dist/mkv2hevc server:~/bin/
```

Läuft ohne Nix-Store-Abhängigkeiten auf jedem x86_64-Linux. Auf dem Server müssen `ffmpeg`/`ffprobe`
(mit libx265) im `PATH` liegen, z.B. per `nix-shell -p ffmpeg-full` oder `environment.systemPackages`.
`HOME` muss gesetzt sein (bei SSH/tmux immer der Fall).

## Betrieb auf dem Archivserver

```sh
tmux new -s hevc mkv2hevc /srv/archiv/makemkv
```

In tmux/screen starten, damit der Batch einen SSH-Abbruch übersteht (`Ctrl+B d` zum Abhängen,
`tmux attach -t hevc` zum Zurückkehren). Das Nix-Paket bringt ffmpeg mit; beim statischen Binary müssen
ffmpeg und ffprobe (mit libx265) im `PATH` liegen oder in der Config unter `[tools]` eingetragen sein.

## Ablauf und Tasten

| Screen | Tasten |
|---|---|
| **1 Auswahl** | `←/→` Verzeichnis, `Space` Datei anhängen, `a` alle MKVs des Verzeichnisses, `g` gehe zu Pfad, `f` auch andere Dateien zeigen, `.` versteckte, `s` Staffel-Trenner anhängen, `Tab` Auftragsliste: `K/J` bzw. `Shift+↑/↓` verschieben (auch Trenner), `s` Trenner nach dem markierten Eintrag, `d` entfernen, `D` leeren · `n` weiter |
| **2 Analyse** | `t` Typ der Datei wechseln (auto → progressiv → TFF → BFF → telecined), `T` Typ auf alle übertragen, `r` neu analysieren · `n` weiter. Ein `?` hinter dem erkannten Typ heißt: nicht eindeutig, `≠` heißt: weicht vom übrigen Verzeichnis ab – bitte prüfen. |
| **3 Ziel** | `↑/↓/Tab` Feld, `Enter` auf Zielverzeichnis öffnet Verzeichnisauswahl (`Space` markiertes / `s` aktuelles wählen, `c` neues Verzeichnis), `F2` oder `Ctrl+F` wechselt zwischen Serien- und Film-Modus · `F10` oder `Ctrl+G` Start |
| **Profile** | `p` (bzw. `Ctrl+P` im Ziel-Screen): `Enter` Wert bearbeiten, `a` Wert für alle Profile, `Ctrl+S` in Config speichern |
| **4 Lauf** | `s` aktuelle Datei überspringen, `q`/`Esc` Batch abbrechen, `Ctrl+C` abbrechen und beenden |

## Benennung

Template-Platzhalter: `{title}`, `{season}`, `{index}` (Folge), `{src}` (Quelldateiname ohne Endung).
Zahlen mit `:02` auf zwei Stellen auffüllen. `.mkv` wird angehängt.

**Mehrere Staffeln in einem Auftrag:** Zwischen die Dateien Staffel-Trenner (`s`) setzen. Die erste Staffel
beginnt bei *Start-Staffel*/*Start-Folge*, jeder Trenner erhöht die Staffel um 1 und beginnt wieder bei Folge 1.
Beispiel mit Start-Staffel 1, Start-Folge 7: `S01E07, S01E08 | S02E01, S02E02 | S03E01 …`

`{title} - S{season:02}E{index:02}` → `Serie - S01E05.mkv`

**Unterverzeichnisse:** Ein `/` im Template legt Unterverzeichnisse im Zielverzeichnis an (werden automatisch erzeugt).
`/` innerhalb von Werten (z.B. Titel „AC/DC“) wird dagegen ersetzt; leere Pfadteile und `..` sind nicht erlaubt.

`Season {season:02}/{title} - S{season:02}E{index:02}` → `Season 01/Serie - S01E05.mkv`

Platzhalter wirken nur im Template. Stehen sie im Zielverzeichnis, zeigt die App einen Hinweis und startet nicht.

**Film-Modus:** `F2` (oder `Ctrl+F`) im Ziel-Screen. Statt Staffel und Folge hat jede Datei einen eigenen Titel: in der
Liste markieren, `Enter`, Titel eingeben (leer = wieder der Vorschlag). Vorgeschlagen wird der Dateiname bzw. bei
MakeMKV-Kürzeln wie `A1_t00` der Verzeichnisname. Staffel-Trenner werden ignoriert. Vorgabe für das Template ist
`movie_template = "{title}/{title}"` in `[naming]` → `Der Clou (1973)/Der Clou (1973).mkv`

## Benachrichtigung

In `[notify]` der Config lässt sich ein Shell-Befehl hinterlegen, der ausgeführt wird,

- wenn der Auftrag durchgelaufen ist (Zusammenfassung), und
- sofort, wenn eine einzelne Datei fehlschlägt (`on_failure = true`, abschaltbar).

Bei manuellem Abbruch gibt es keine Meldung. Die Daten stehen als Umgebungsvariablen `MKV2HEVC_*` bereit
(Liste in `config.example.toml`), u.a. `MKV2HEVC_TITLE` (Betreff, nur ASCII) und `MKV2HEVC_BODY` (Text).

```toml
[notify]
# ntfy – Push aufs Handy
command = 'curl -fsS -m 20 -H "Title: $MKV2HEVC_TITLE" -H "Tags: $MKV2HEVC_STATUS" -d "$MKV2HEVC_BODY" https://ntfy.sh/MEIN-GEHEIMES-TOPIC'
# oder E-Mail über sendmail (msmtp, postfix …)
# command = 'printf "To: %s\nSubject: %s\nContent-Type: text/plain; charset=UTF-8\n\n%s\n" "ich@example.org" "$MKV2HEVC_TITLE" "$MKV2HEVC_BODY" | sendmail -t'
on_failure = true
bell = true
```

Einrichtung prüfen: `mkv2hevc --test-notify` sendet je eine Beispielmeldung für „Datei fehlgeschlagen“ und
„Auftrag beendet“ und zeigt Fehler des Befehls an. Der Befehl darf höchstens 30 Sekunden laufen; schlägt er fehl,
steht das im Log-Fenster, der Auftrag selbst ist davon nicht betroffen.

`bell = true` sendet zusätzlich die Terminal-Glocke: tmux markiert das Fenster in der Statuszeile.

## Dateien

| Pfad | Inhalt |
|---|---|
| `~/.config/mkv2hevc/config.toml` | Konfiguration (siehe `config.example.toml`) |
| `~/.local/state/mkv2hevc/jobs/*.json` | Aufträge inkl. Status (für Fortsetzen) |
| `~/.local/state/mkv2hevc/logs/<auftrag>/NNN-<datei>.log` | ffmpeg-Ausgabe je Datei inkl. Aufruf |

## Scan-Typ-Erkennung

1. `ffmpeg -vf idet` prüft **5 Stichproben zu je 400 Frames**, verteilt bei 10, 30, 50, 70 und 90 % der Laufzeit
   (kurze Dateien: eine zusammenhängende Stichprobe). Stellen mit weniger als 30 % auswertbaren Frames
   (dunkle oder ruhige Szenen) zählen nicht mit.
2. Bei ~29,97 fps und > 25 % wiederholten Feldern → **telecined** (3:2-Pulldown, Profil `telecined`).
3. Bei > 20 % interlaced Frames mit klar dominanter Halbbildreihenfolge (≥ 80 % TFF oder BFF) → **interlaced**.
4. Sonst → **progressiv**.

ffprobe `field_order` bestimmt den Typ nur, wenn idet fehlschlägt – progressive PAL-DVDs sind oft als „top first“ markiert.

- `?` = unsicher: Stichproben widersprechen sich (gemischtes Material), zu wenige sind auswertbar oder die
  Halbbildreihenfolge ist nicht eindeutig. Die Details zeigen den Grund und das Ergebnis jeder Stichprobe.
  Ausnahme: Weicht nur eine Stichprobe ab, sind dort weniger als 50 % der Frames betroffen und widerspricht ihre
  Halbbildreihenfolge `field_order`, gilt das als Fehlalarm. Das `?` entfällt, die Details erwähnen es.
- `≠` = der Typ weicht von der Mehrheit der Dateien im selben Verzeichnis ab (ab 3 Dateien).

Alle Schwellwerte stehen in `[analysis]` der Config.
