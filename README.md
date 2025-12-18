# ribbit

A terminal recording tool with precise timing, interactive replay, and video export.

Record terminal sessions. Replay them with full control. Export to MP4.

---

## Installation

```bash
cargo install --path .
```

Requires `ffmpeg` for video export:
```bash
# macOS
brew install ffmpeg

# Ubuntu/Debian
sudo apt install ffmpeg
```

---

## Quick Start

**Record a command:**
```bash
ribbit -- cargo build
```

**Replay the recording:**
```bash
ribbit replay ~/.ribbit/2024-01-15-001-cargo.json
```

**Export to video:**
```bash
ribbit export recording.json -o demo.mp4
```

---

## Commands

### Record

```bash
ribbit -- <command> [args...]
```

Captures terminal output with millisecond-precision timing. Recordings are saved to `~/.ribbit/`.

### Replay

```bash
ribbit replay <path>
```

Interactive playback with speed control, seeking, and keyboard navigation.

| Key | Action |
|-----|--------|
| `Space` | Play / Pause |
| `+` `-` | Adjust speed (0.125x–16x) |
| `h` `l` | Skip ±5 seconds |
| `,` `.` | Step frame by frame |
| `1`–`9` | Jump to 10%–90% |
| `0` `$` | Jump to start / end |
| `?` | Help |
| `q` | Quit |

### List

```bash
ribbit list
```

Shows recent recordings.

### Export

```bash
ribbit export <path> [options]
```

Renders a recording to MP4 video.

| Option | Description |
|--------|-------------|
| `-o, --output` | Output file path |
| `--fps` | Frame rate (default: 60) |
| `--font-size` | Font size in pixels (default: 14) |
| `--font` | Path to custom TTF font |
| `--linear` | Force linear mode |

---

## Grouped Mode

For commands with structured output (build logs, test results, CI pipelines), ribbit can organize output into collapsible, searchable groups.

### Generate a Config

```bash
# Record and analyze in one step
ribbit init -- npm test

# Or analyze an existing recording
ribbit analyze ~/.ribbit/recording.json
```

Config generation uses Claude to identify patterns in your output. Requires `ANTHROPIC_API_KEY` or the Claude CLI.

### Grouped Replay Controls

| Key | Action |
|-----|--------|
| `j` `k` | Navigate groups |
| `Enter` | Expand / collapse |
| `a` `A` | Expand all / collapse all |
| `/` | Search |
| `n` `N` | Next / previous match |
| `t` | Filter by tag |
| `T` | Show errors only |
| `v` | Toggle raw view |

### Config Format

Configs live in `~/.ribbit/config/{command}.yml`:

```yaml
groups:
  # Single-line pattern
  - name: compile
    color: cyan
    pattern: '^Compiling\s+(\S+)'
    summary: 'Compiling $1'
    bundle: true
    bundle_summary: 'Compiled {count} crates'

  # Multi-line pattern
  - name: error
    color: red
    start: '^error\[E'
    end: '^\s*$'
    summary: '{first_line}'
    tags: [error]
    collapsed: false

  # Nested groups
  - name: test_file
    color: blue
    start: '^Running\s+(.+)$'
    end: '^$'
    summary: '$1'
    children:
      - name: test_pass
        color: green
        pattern: '^\s+✓'
        bundle: true

default_collapsed: true
```

### Pattern Reference

**Single-line:** Match individual lines with `pattern`

**Multi-line:** Match ranges with `start` and `end`

**Summary placeholders:**
- `$1`–`$9` — Capture groups
- `{name}` — Named captures
- `{first_line}` — First line of group
- `{line_count}` — Line count
- `{count}` — Bundle count

**Transforms:** `truncate_path`, `collapse_stack`, `dedupe_lines`, `strip_timestamps`

**Colors:** `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `gray`, `white`, or `#RRGGBB`

---

## Recording Format

Recordings are JSON:

```json
{
  "version": 1,
  "command": ["cargo", "build"],
  "terminal_size": { "cols": 120, "rows": 40 },
  "start_time": "2024-01-15T10:30:00Z",
  "duration_ms": 12500,
  "exit_code": 0,
  "events": [
    { "time_ms": 0, "data": "Compiling..." },
    { "time_ms": 150, "data": "..." }
  ]
}
```

---

## License

MIT
