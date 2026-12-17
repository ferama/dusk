//! dusk: what is using your disk, as a tree with size bars.

mod scan;
mod sys;

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// Like `println!`, but exits quietly when stdout is closed (e.g. `dusk | head`)
/// instead of panicking.
macro_rules! out {
    ($($arg:tt)*) => {{
        if writeln!(std::io::stdout().lock(), $($arg)*).is_err() {
            std::process::exit(0);
        }
    }};
}

const BAR_WIDTH: usize = 24;
const NAME_MAX: usize = 22;
const GIB: u64 = 1 << 30;

const HELP: &str = "\
dusk: what is using your disk

Usage: dusk [options] [DIR...]

Without directories it scans your home and the main system directories.

Options:
  -m, --min SIZE        minimum size to become a tree branch (default 5G)
  -n, --note-min SIZE   minimum size to be listed in the dim notes (default 1G)
  -d, --depth N         maximum depth (default 4)
      --notes N         maximum number of notes per row (default 4)
  -j, --threads N       scanning threads (default 32)
  -h, --help            show this help

SIZE accepts K, M, G, T suffixes (e.g. 500M, 2G).
Set NO_COLOR=1 to disable colors.";

struct Opts {
    roots: Vec<PathBuf>,
    explicit: bool,
    min: u64,
    note_min: u64,
    depth: usize,
    notes: usize,
    threads: usize,
}

fn parse_size(s: &str) -> Result<u64, String> {
    let t = s.trim().to_ascii_uppercase();
    let t = t.strip_suffix('B').unwrap_or(&t);
    let (num, mult) = match t.chars().last() {
        Some('K') => (&t[..t.len() - 1], 1u64 << 10),
        Some('M') => (&t[..t.len() - 1], 1 << 20),
        Some('G') => (&t[..t.len() - 1], 1 << 30),
        Some('T') => (&t[..t.len() - 1], 1 << 40),
        _ => (t, 1),
    };
    num.parse::<f64>()
        .map(|v| (v * mult as f64) as u64)
        .map_err(|_| format!("invalid size: {s}"))
}

fn expand(p: &str) -> PathBuf {
    let path = match p.strip_prefix('~') {
        Some(rest) => sys::home().join(rest.trim_start_matches(['/', '\\'])),
        None => PathBuf::from(p),
    };
    sys::absolute(&path)
}

fn parse_args() -> Result<Opts, String> {
    let mut o = Opts {
        roots: Vec::new(),
        explicit: false,
        min: 5 * GIB,
        note_min: GIB,
        depth: 4,
        notes: 4,
        threads: 32,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = |name: &str| args.next().ok_or(format!("{name} requires a value"));
        match a.as_str() {
            "-h" | "--help" => {
                out!("{HELP}");
                std::process::exit(0);
            }
            "-m" | "--min" => o.min = parse_size(&val(&a)?)?,
            "-n" | "--note-min" => o.note_min = parse_size(&val(&a)?)?,
            "-d" | "--depth" => o.depth = val(&a)?.parse().map_err(|_| "invalid depth")?,
            "--notes" => o.notes = val(&a)?.parse().map_err(|_| "invalid number of notes")?,
            "-j" | "--threads" => {
                o.threads = val(&a)?.parse().map_err(|_| "invalid number of threads")?
            }
            s if s.starts_with('-') && s.len() > 1 => {
                return Err(format!("unknown option: {s}"));
            }
            s => o.roots.push(expand(s)),
        }
    }
    o.explicit = !o.roots.is_empty();
    if !o.explicit {
        o.roots = sys::default_roots()
            .iter()
            .map(|r| sys::absolute(r))
            .filter(|p| p.is_dir())
            .collect();
    }
    Ok(o)
}

// ---------------------------------------------------------------- style

struct Style {
    color: bool,
}

impl Style {
    fn paint(&self, code: &str, s: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
    fn dim(&self, s: &str) -> String {
        self.paint("2", s)
    }
    fn bold(&self, s: &str) -> String {
        self.paint("1", s)
    }
    fn by_size(&self, n: u64, s: &str) -> String {
        if n >= 20 * GIB {
            self.paint("1;31", s)
        } else if n >= 10 * GIB {
            self.paint("33", s)
        } else {
            s.to_string()
        }
    }
}

fn human(n: u64) -> String {
    for (unit, size) in [
        ("T", 1u64 << 40),
        ("G", 1 << 30),
        ("M", 1 << 20),
        ("K", 1 << 10),
    ] {
        if n >= size {
            let v = n as f64 / size as f64;
            return if v < 10.0 {
                format!("{v:.1} {unit}B")
            } else {
                format!("{v:.0} {unit}B")
            };
        }
    }
    format!("{n} B")
}

/// Shortens a name for the notes by cutting its middle: sibling names often
/// share a long prefix, so the end is what tells them apart.
fn short(name: &str) -> String {
    let len = name.chars().count();
    if len <= NAME_MAX {
        return name.to_string();
    }
    let head = (NAME_MAX - 3) / 3;
    let tail = NAME_MAX - 3 - head;
    let start: String = name.chars().take(head).collect();
    let end: String = name.chars().skip(len - tail).collect();
    format!("{start}...{end}")
}

/// Bar with eighth-of-a-cell resolution; returns (bar, cells used).
fn bar(n: u64, scale: u64) -> (String, usize) {
    const PARTS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
    let eighths = if scale == 0 {
        0
    } else {
        (n as f64 / scale as f64 * (BAR_WIDTH * 8) as f64) as usize
    };
    let full = (eighths / 8).min(BAR_WIDTH);
    let mut s = "█".repeat(full);
    let mut cells = full;
    if full < BAR_WIDTH && eighths % 8 > 0 {
        s.push(PARTS[eighths % 8]);
        cells += 1;
    }
    (s, cells)
}

// ---------------------------------------------------------------- tree

struct Row {
    prefix: String,
    label: String,
    size: u64,
    note: String,
    root: bool,
}

struct Tree<'a> {
    scan: &'a scan::Scan,
    children: Vec<Vec<usize>>,
    opts: &'a Opts,
}

impl<'a> Tree<'a> {
    fn new(scan: &'a scan::Scan, opts: &'a Opts) -> Self {
        let mut children = vec![Vec::new(); scan.dirs.len()];
        for (i, d) in scan.dirs.iter().enumerate() {
            if let Some(p) = d.parent {
                children[p].push(i);
            }
        }
        for c in &mut children {
            c.sort_by_key(|&i| std::cmp::Reverse(scan.dirs[i].size));
        }
        Tree {
            scan,
            children,
            opts,
        }
    }

    fn size(&self, i: usize) -> u64 {
        self.scan.dirs[i].size
    }

    fn name(&self, i: usize) -> String {
        let p = &self.scan.dirs[i].path;
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.display().to_string())
    }

    /// Collapses chains where one child holds almost everything (>= 90%).
    fn collapse(&self, mut i: usize) -> (usize, String) {
        let mut label = self.name(i);
        while let Some(&k) = self.children[i].first() {
            if (self.size(k) as f64) < 0.9 * self.size(i) as f64 {
                break;
            }
            i = k;
            label = format!("{label}{}{}", std::path::MAIN_SEPARATOR, self.name(i));
        }
        (i, label)
    }

    fn notes(&self, i: usize) -> String {
        self.children[i]
            .iter()
            .filter(|&&k| self.size(k) >= self.opts.note_min && self.size(k) < self.opts.min)
            .take(self.opts.notes)
            .map(|&k| format!("{} {}", short(&self.name(k)), human(self.size(k))))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn rows(&self, root: usize, label: String) -> Vec<Row> {
        let mut out = Vec::new();
        self.visit(root, Some(label), "", "", &mut out);
        out
    }

    fn visit(
        &self,
        i: usize,
        root_label: Option<String>,
        prefix: &str,
        connector: &str,
        out: &mut Vec<Row>,
    ) {
        let is_root = root_label.is_some();
        let (end, label) = match root_label {
            Some(l) => (i, l),
            None => self.collapse(i),
        };
        out.push(Row {
            prefix: format!("{prefix}{connector}"),
            label,
            size: self.size(i),
            note: self.notes(end),
            root: is_root,
        });
        let kids: Vec<usize> = self.children[end]
            .iter()
            .copied()
            .filter(|&k| self.size(k) >= self.opts.min)
            .collect();
        let child_prefix = match connector {
            "├─ " => format!("{prefix}│  "),
            "└─ " => format!("{prefix}   "),
            _ => prefix.to_string(),
        };
        for (n, &k) in kids.iter().enumerate() {
            let conn = if n + 1 == kids.len() {
                "└─ "
            } else {
                "├─ "
            };
            self.visit(k, None, &child_prefix, conn, out);
        }
    }
}

// ---------------------------------------------------------------- output

/// `~`-relative path for display.
fn display_path(p: &Path, home: &Path) -> String {
    match p.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// 1234567 -> "1,234,567".
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Keeps the end of `s` (the most specific part of a path) within `room` cells.
fn keep_tail(s: &str, room: usize) -> String {
    let len = s.chars().count();
    if len <= room {
        s.to_string()
    } else if room < 4 {
        String::new()
    } else {
        "...".to_string() + &s.chars().skip(len - (room - 3)).collect::<String>()
    }
}

/// Live progress line on stderr, redrawn in place with `\r`. It uses no
/// ANSI sequences, so it also works on consoles without VT support.
struct ProgressLine {
    width: usize,
    home: PathBuf,
    tick: AtomicUsize,
}

impl ProgressLine {
    const SPINNER: &[char] = if cfg!(windows) {
        &['|', '/', '-', '\\']
    } else {
        &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏']
    };

    fn draw(&self, p: &scan::Progress) {
        let i = self.tick.fetch_add(1, Ordering::Relaxed);
        let head = format!(
            "{} Scanning  {} files · {} · {:.1} s · ",
            Self::SPINNER[i % Self::SPINNER.len()],
            thousands(p.files),
            human(p.bytes),
            p.elapsed.as_secs_f64()
        );
        let room = self.width.saturating_sub(head.chars().count() + 1);
        let line = head + &keep_tail(&display_path(p.current, &self.home), room);
        // Pad to the full width so a shorter line hides the previous one.
        let pad = self.width.saturating_sub(line.chars().count() + 1);
        let mut err = std::io::stderr().lock();
        let _ = write!(err, "\r{line}{}", " ".repeat(pad));
        let _ = err.flush();
    }

    fn clear(&self) {
        let mut err = std::io::stderr().lock();
        let _ = write!(err, "\r{}\r", " ".repeat(self.width.saturating_sub(1)));
        let _ = err.flush();
    }
}

fn print_summary(st: &Style) {
    let Some(du) = sys::disk_usage(&sys::summary_target()) else {
        return;
    };
    let pct = du.used as f64 / du.total as f64;
    let filled = ((pct * 30.0) as usize).min(30);
    let code = if pct > 0.85 {
        "31"
    } else if pct > 0.7 {
        "33"
    } else {
        "32"
    };
    out!(
        "{}  {}{} {:.0}%   {} used · {} free · {} total\n",
        st.bold("Disk"),
        st.paint(code, &"█".repeat(filled)),
        st.dim(&"░".repeat(30 - filled)),
        pct * 100.0,
        human(du.used),
        st.bold(&human(du.free)),
        human(du.total),
    );
}

fn render(blocks: &[Vec<Row>], scale: u64, st: &Style) {
    let term = sys::term_width();
    for rows in blocks {
        for r in rows {
            let (b, cells) = bar(r.size, scale);
            let size = format!("{:>7}", human(r.size));
            let indent = 7 + 1 + BAR_WIDTH + 2 + r.prefix.chars().count();
            // Full name whenever it fits; otherwise its end, never below NAME_MAX.
            let label = keep_tail(&r.label, term.saturating_sub(indent + 1).max(NAME_MAX));
            let name = if r.root {
                st.bold(&label)
            } else {
                label.clone()
            };
            let mut line = format!(
                "{} {}{}  {}{}",
                st.by_size(r.size, &size),
                st.by_size(r.size, &b),
                st.dim(&"·".repeat(BAR_WIDTH - cells)),
                st.dim(&r.prefix),
                name
            );
            let used = indent + label.chars().count();
            let room = term.saturating_sub(used + 6); // margin: never wrap
            if !r.note.is_empty() && room > 12 {
                let mut note = r.note.clone();
                if note.chars().count() > room {
                    note = note
                        .chars()
                        .take(room - 3)
                        .collect::<String>()
                        .trim_end_matches([',', ' '])
                        .to_string()
                        + "...";
                }
                line += &format!("  {}", st.dim(&format!("({note})")));
            }
            out!("{line}");
        }
        out!();
    }
}

fn main() -> ExitCode {
    let opts = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("dusk: {e}\nTry `dusk --help`.");
            return ExitCode::from(2);
        }
    };
    let st = Style {
        color: sys::color_enabled(),
    };

    print_summary(&st);
    let progress = std::io::stderr().is_terminal().then(|| ProgressLine {
        width: sys::term_width(),
        home: sys::home(),
        tick: AtomicUsize::new(0),
    });
    let draw = |p: &scan::Progress| {
        if let Some(line) = &progress {
            line.draw(p);
        }
    };

    let t0 = Instant::now();
    let result = scan::scan(
        &opts.roots,
        opts.depth,
        opts.threads,
        progress
            .is_some()
            .then_some(&draw as &(dyn Fn(&scan::Progress) + Sync)),
    );
    let elapsed = t0.elapsed();
    if let Some(line) = &progress {
        line.clear();
    }

    let tree = Tree::new(&result, &opts);
    let home = sys::home();
    let mut roots: Vec<usize> = result
        .roots
        .iter()
        .copied()
        .filter(|&i| opts.explicit || result.dirs[i].size >= opts.min)
        .collect();
    roots.sort_by_key(|&i| std::cmp::Reverse(result.dirs[i].size));

    if roots.is_empty() {
        out!("No directory above {}.", human(opts.min));
    } else {
        let scale = result.dirs[roots[0]].size;
        let blocks: Vec<Vec<Row>> = roots
            .iter()
            .map(|&i| tree.rows(i, display_path(&result.dirs[i].path, &home)))
            .collect();
        render(&blocks, scale, &st);
    }
    out!(
        "{}",
        st.dim(&format!(
            "{} files scanned in {:.1} s",
            result.files,
            elapsed.as_secs_f64()
        ))
    );
    ExitCode::SUCCESS
}
