# dusk

What is using your disk: a fast parallel scan, shown as a tree with size bars.
Works on macOS, Linux and Windows, with no external dependencies.

```
$ dusk
Disk  ██████████████████████░░░░░░░░ 74%   339 GB used · 121 GB free · 460 GB total

 199 GB ████████████████████████  ~  (.rustup 4.9 GB, Music 4.3 GB, .npm 2.1 GB)
  87 GB ██████████▍·············  ├─ projects  (website 3.8 GB, notes 1.7 GB)
  70 GB ████████▍···············  │  ├─ game-engine
  22 GB ██▋·····················  │  │  ├─ .claude/worktrees
  20 GB ██▍·····················  │  │  ├─ engine/target
 8.9 GB █·······················  │  │  └─ dist/clips
  58 GB ██████▉·················  ├─ Library  (pnpm 3.2 GB, Android 3.1 GB, Mail 1.7 GB)
  16 GB █▉······················  │  ├─ Application Support
 9.6 GB █▏······················  │  │  └─ Google/Chrome
  14 GB █▋······················  │  └─ Containers/com.docker.docker/Data
 ...

  23 GB ██▋·····················  /Applications  (iMovie.app 3.7 GB, Xcode.app 2.2 GB, ...)

2662906 files scanned in 9.0 s
```

## Usage

```
dusk                      # home + main system directories
dusk ~/projects           # a single directory
dusk -m 1G -d 6 ~/Library # lower threshold, more levels
dusk --help
```

- Directories above `--min` (default 5G) become branches of the tree.
- Subdirectories between `--note-min` (default 1G) and `--min` are listed dimmed in parentheses.
- Chains where one child holds almost everything are collapsed (`dist/clips`).
- Set `NO_COLOR=1` to disable colors.

Directories scanned when no argument is given:

| OS | Directories |
|---|---|
| macOS | `~`, `/private/tmp`, `/Applications`, `/opt`, `/Library`, `/private/var` |
| Linux | `~`, `/usr`, `/var`, `/opt`, `/tmp`, `/srv`, `/snap` |
| Windows | `%USERPROFILE%`, `%ProgramFiles%`, `%ProgramFiles(x86)%`, `%ProgramData%`, `%SystemRoot%` |

## Why it is fast

- **Thread pool** (32 threads by default) over a shared queue of
  directories: scanning is bound by system call latency, not by CPU.
- **macOS**: `getattrlistbulk(2)` returns name, type, inode, link count and
  allocated size for hundreds of entries per system call, instead of one
  `lstat` per file.
- **Linux**: entry types come from `getdents` (`d_type`), then one `statx`
  relative to the open directory for each file.
- **Windows**: `FindFirstFile`/`FindNextFile` already return size and
  attributes, so there is no extra call per file.
- Only directories down to `--depth` are kept in memory; deeper ones add
  their bytes to their ancestor.

On a Mac with ~2.7 million files it is about 6x faster than `du -xk -d 4`.

## Semantics

Same as `du -x`:

- **allocated size** on disk (macOS and Linux); on Windows the logical size,
  because the allocated size would need one extra call per file;
- stays on the **starting filesystem**; on Windows junctions and mount points
  are not followed;
- files with multiple **hard links** are counted once (macOS and Linux);
- symbolic links are not followed;
- directories that cannot be read (permissions) are skipped.

## Installation

Prebuilt binaries for macOS, Linux and Windows (x86_64 and arm64) are on the
[releases](https://github.com/ferama/dusk/releases) page: download the
archive, extract `dusk` (or `dusk.exe`) and put it on your `PATH`.

From source:

```
cargo install --git https://github.com/ferama/dusk
```

or from a clone:

```
cargo install --path .
```

### Cross-compiling

```
# static Linux binary
cargo build --release --target x86_64-unknown-linux-musl

# Windows (with mingw-w64)
cargo build --release --target x86_64-pc-windows-gnu \
  --config 'target.x86_64-pc-windows-gnu.linker="x86_64-w64-mingw32-gcc"'
```

No external crates: system calls are declared by hand in
[`src/sys.rs`](src/sys.rs).

### Releasing a version

Bump `version` in `Cargo.toml`, then:

```
git tag v0.2.0 && git push origin v0.2.0
```

The `Release` workflow builds for every platform and publishes a GitHub
release with the archives and `SHA256SUMS`. The tag must match the version
in `Cargo.toml`.

## License

MIT, see [LICENSE](LICENSE).
