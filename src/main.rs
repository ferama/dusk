//! dusk: cosa occupa spazio su disco, come albero con barre.

mod scan;
mod sys;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

/// Come `println!`, ma se stdout è chiuso (es. `dusk | head`) esce in silenzio
/// invece di andare in panic.
macro_rules! out {
    ($($arg:tt)*) => {{
        use std::io::Write;
        if writeln!(std::io::stdout().lock(), $($arg)*).is_err() {
            std::process::exit(0);
        }
    }};
}

const BAR_WIDTH: usize = 24;
const NAME_MAX: usize = 22;
const GIB: u64 = 1 << 30;

const HELP: &str = "\
dusk: cosa occupa spazio su disco

Uso: dusk [opzioni] [CARTELLA...]

Senza cartelle analizza la home e le principali cartelle di sistema.

Opzioni:
  -m, --min SIZE        soglia per diventare un ramo dell'albero (default 5G)
  -n, --note-min SIZE   soglia per comparire tra le note in grigio (default 1G)
  -d, --depth N         profondità massima (default 4)
      --notes N         numero massimo di note per riga (default 4)
  -j, --threads N       thread di scansione (default 32)
  -h, --help            mostra questo aiuto

SIZE accetta suffissi K, M, G, T (es. 500M, 2G).
Colori disattivabili con NO_COLOR=1.";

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
        .map_err(|_| format!("dimensione non valida: {s}"))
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
        let mut val = |name: &str| args.next().ok_or(format!("{name} richiede un valore"));
        match a.as_str() {
            "-h" | "--help" => {
                out!("{HELP}");
                std::process::exit(0);
            }
            "-m" | "--min" => o.min = parse_size(&val(&a)?)?,
            "-n" | "--note-min" => o.note_min = parse_size(&val(&a)?)?,
            "-d" | "--depth" => o.depth = val(&a)?.parse().map_err(|_| "profondità non valida")?,
            "--notes" => o.notes = val(&a)?.parse().map_err(|_| "numero di note non valido")?,
            "-j" | "--threads" => {
                o.threads = val(&a)?
                    .parse()
                    .map_err(|_| "numero di thread non valido")?
            }
            s if s.starts_with('-') && s.len() > 1 => {
                return Err(format!("opzione sconosciuta: {s}"));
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

// ---------------------------------------------------------------- stile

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

fn short(name: &str) -> String {
    if name.chars().count() <= NAME_MAX {
        name.to_string()
    } else {
        name.chars().take(NAME_MAX - 3).collect::<String>() + "..."
    }
}

/// Barra a ottavi di carattere; ritorna (barra, celle occupate).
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

// ---------------------------------------------------------------- albero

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

    /// Comprime le catene in cui un figlio contiene quasi tutto (>= 90%).
    fn collapse(&self, mut i: usize) -> (usize, String) {
        let mut label = short(&self.name(i));
        while let Some(&k) = self.children[i].first() {
            if (self.size(k) as f64) < 0.9 * self.size(i) as f64 {
                break;
            }
            i = k;
            label = format!(
                "{label}{}{}",
                std::path::MAIN_SEPARATOR,
                short(&self.name(i))
            );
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
        "{}  {}{} {:.0}%   {} usati · {} liberi · {} totali\n",
        st.bold("Disco"),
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
            let name = if r.root {
                st.bold(&r.label)
            } else {
                r.label.clone()
            };
            let mut line = format!(
                "{} {}{}  {}{}",
                st.by_size(r.size, &size),
                st.by_size(r.size, &b),
                st.dim(&"·".repeat(BAR_WIDTH - cells)),
                st.dim(&r.prefix),
                name
            );
            let used = 7 + 1 + BAR_WIDTH + 2 + r.prefix.chars().count() + r.label.chars().count();
            let room = term.saturating_sub(used + 6); // margine: niente a capo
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
            eprintln!("dusk: {e}\nProva `dusk --help`.");
            return ExitCode::from(2);
        }
    };
    let st = Style {
        color: sys::color_enabled(),
    };

    print_summary(&st);
    let t0 = Instant::now();
    let result = scan::scan(&opts.roots, opts.depth, opts.threads);
    let elapsed = t0.elapsed();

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
        out!("Nessuna cartella sopra {}.", human(opts.min));
    } else {
        let scale = result.dirs[roots[0]].size;
        let blocks: Vec<Vec<Row>> = roots
            .iter()
            .map(|&i| {
                let p = &result.dirs[i].path;
                let label = match p.strip_prefix(&home) {
                    Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
                    Ok(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
                    Err(_) => p.display().to_string(),
                };
                tree.rows(i, label)
            })
            .collect();
        render(&blocks, scale, &st);
    }
    out!(
        "{}",
        st.dim(&format!(
            "{} file analizzati in {:.1} s",
            result.files,
            elapsed.as_secs_f64()
        ))
    );
    ExitCode::SUCCESS
}
