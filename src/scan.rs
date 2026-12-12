//! Scansione parallela: una coda di cartelle condivisa da molti thread.
//!
//! Le cartelle fino a `max_depth` diventano nodi del risultato; quelle più
//! profonde sommano i loro byte nel nodo antenato più vicino. Come `du -x`
//! resta sul filesystem di partenza e conta una volta sola i file con più
//! hard link.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// Una voce di cartella, come la restituisce il backend di lettura.
pub struct Entry<'a> {
    pub name: &'a OsStr,
    pub is_dir: bool,
    pub dev: u64,
    pub ino: u64,
    pub nlink: u64,
    /// Byte allocati su disco.
    pub alloc: u64,
}

/// Una cartella del risultato, con la dimensione totale (sottocartelle incluse).
pub struct Dir {
    pub path: PathBuf,
    pub parent: Option<usize>,
    pub size: u64,
}

pub struct Scan {
    pub dirs: Vec<Dir>,
    /// Indice in `dirs` di ogni radice valida, nell'ordine dato.
    pub roots: Vec<usize>,
    pub files: u64,
}

struct Node {
    index: usize,
    size: AtomicU64,
}

struct Task {
    path: PathBuf,
    depth: usize,
    acc: Arc<Node>,
    dev: u64,
}

struct Queue {
    tasks: Vec<Task>,
    pending: usize, // in coda + in lavorazione
}

const SHARDS: usize = 64;

/// Cartella riportata: percorso, indice del padre, accumulatore dei byte.
type NodeEntry = (PathBuf, Option<usize>, Arc<Node>);

struct Shared {
    queue: Mutex<Queue>,
    cond: Condvar,
    nodes: Mutex<Vec<NodeEntry>>,
    seen: Vec<Mutex<HashSet<(u64, u64)>>>,
    files: AtomicU64,
    max_depth: usize,
    threads: usize,
}

impl Shared {
    fn new_node(&self, path: PathBuf, parent: Option<usize>) -> Arc<Node> {
        let mut nodes = self.nodes.lock().unwrap();
        let node = Arc::new(Node {
            index: nodes.len(),
            size: AtomicU64::new(0),
        });
        nodes.push((path, parent, node.clone()));
        node
    }

    /// true se è la prima volta che incontriamo questo inode.
    fn first_link(&self, dev: u64, ino: u64) -> bool {
        let shard = (ino.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize % SHARDS;
        self.seen[shard].lock().unwrap().insert((dev, ino))
    }

    fn process(&self, task: &Task, buf: &mut [u8]) {
        let mut local = 0u64;
        let mut files = 0u64;
        let mut subdirs = Vec::new();

        let mut visit = |e: Entry| {
            if e.is_dir {
                if e.dev == task.dev {
                    subdirs.push(task.path.join(e.name));
                }
            } else {
                files += 1;
                if e.nlink <= 1 || self.first_link(e.dev, e.ino) {
                    local += e.alloc;
                }
            }
        };
        // Le cartelle illeggibili (permessi, sparite nel frattempo) si saltano.
        let _ = read_dir(&task.path, buf, &mut visit);

        task.acc.size.fetch_add(local, Ordering::Relaxed);
        self.files.fetch_add(files, Ordering::Relaxed);
        if subdirs.is_empty() {
            return;
        }

        let depth = task.depth + 1;
        let tasks: Vec<Task> = subdirs
            .into_iter()
            .map(|path| {
                let acc = if depth <= self.max_depth {
                    self.new_node(path.clone(), Some(task.acc.index))
                } else {
                    task.acc.clone()
                };
                Task {
                    path,
                    depth,
                    acc,
                    dev: task.dev,
                }
            })
            .collect();
        let n = tasks.len();
        let mut q = self.queue.lock().unwrap();
        q.pending += n;
        q.tasks.extend(tasks);
        drop(q);
        // Sveglia solo quanti thread servono: notify_all a ogni cartella
        // scatenerebbe una ressa di 64 thread sullo stesso lock.
        for _ in 0..n.min(self.threads) {
            self.cond.notify_one();
        }
    }

    fn worker(&self) {
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let task = {
                let mut q = self.queue.lock().unwrap();
                loop {
                    if let Some(t) = q.tasks.pop() {
                        break t;
                    }
                    if q.pending == 0 {
                        return;
                    }
                    q = self.cond.wait(q).unwrap();
                }
            };
            self.process(&task, &mut buf);
            let mut q = self.queue.lock().unwrap();
            q.pending -= 1;
            if q.pending == 0 {
                self.cond.notify_all();
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn read_dir(path: &Path, buf: &mut [u8], f: &mut dyn FnMut(Entry)) -> std::io::Result<()> {
    use std::fs::OpenOptions;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    const O_NOFOLLOW: i32 = 0x0000_0100;
    const O_DIRECTORY: i32 = 0x0010_0000;
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(O_DIRECTORY | O_NOFOLLOW)
        .open(path)?;
    crate::sys::bulk::for_each(dir.as_raw_fd(), buf, f)
}

/// Linux e altri Unix: read_dir (getdents) + statx relativa alla cartella
/// aperta. Il tipo arriva da d_type, quindi le cartelle non costano una stat.
#[cfg(all(unix, not(target_os = "macos")))]
fn read_dir(path: &Path, _buf: &mut [u8], f: &mut dyn FnMut(Entry)) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    for e in fs::read_dir(path)? {
        let Ok(e) = e else { continue };
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name();
        if ft.is_dir() {
            // serve solo il device, per non uscire dal filesystem
            let Ok(md) = e.metadata() else { continue };
            f(Entry {
                name: &name,
                is_dir: true,
                dev: md.dev(),
                ino: 0,
                nlink: 1,
                alloc: 0,
            });
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        f(Entry {
            name: &name,
            is_dir: false,
            dev: md.dev(),
            ino: md.ino(),
            nlink: md.nlink(),
            alloc: md.blocks() * 512,
        });
    }
    Ok(())
}

/// Windows: read_dir usa FindFirstFile/FindNextFile, che restituiscono già
/// dimensione e attributi: nessuna chiamata in più per file. Junction e link
/// simbolici risultano come symlink e non vengono seguiti. La dimensione è
/// quella logica (lo spazio allocato richiederebbe una chiamata per file).
#[cfg(windows)]
fn read_dir(path: &Path, _buf: &mut [u8], f: &mut dyn FnMut(Entry)) -> std::io::Result<()> {
    for e in fs::read_dir(path)? {
        let Ok(e) = e else { continue };
        let Ok(md) = e.metadata() else { continue };
        let name = e.file_name();
        let ft = md.file_type();
        let is_dir = ft.is_dir() && !ft.is_symlink();
        let alloc = if is_dir || ft.is_symlink() {
            0
        } else {
            md.len()
        };
        f(Entry {
            name: &name,
            is_dir,
            dev: 0,
            ino: 0,
            nlink: 1,
            alloc,
        });
    }
    Ok(())
}

pub fn scan(roots: &[PathBuf], max_depth: usize, threads: usize) -> Scan {
    let shared = Shared {
        queue: Mutex::new(Queue {
            tasks: Vec::new(),
            pending: 0,
        }),
        cond: Condvar::new(),
        nodes: Mutex::new(Vec::new()),
        seen: (0..SHARDS).map(|_| Mutex::new(HashSet::new())).collect(),
        files: AtomicU64::new(0),
        max_depth,
        threads: threads.max(1),
    };

    let mut root_idx = Vec::new();
    for root in roots {
        let Ok(md) = fs::symlink_metadata(root) else {
            continue;
        };
        if !md.is_dir() {
            continue;
        }
        let acc = shared.new_node(root.clone(), None);
        root_idx.push(acc.index);
        let mut q = shared.queue.lock().unwrap();
        q.pending += 1;
        q.tasks.push(Task {
            path: root.clone(),
            depth: 0,
            acc,
            dev: crate::sys::root_dev(&md),
        });
    }

    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| shared.worker());
        }
    });

    // I figli hanno sempre indice maggiore del padre: scorrendo all'indietro
    // ogni nodo è completo quando viene sommato nel padre.
    let nodes = shared.nodes.into_inner().unwrap();
    let mut dirs: Vec<Dir> = nodes
        .into_iter()
        .map(|(path, parent, node)| Dir {
            path,
            parent,
            size: node.size.load(Ordering::Relaxed),
        })
        .collect();
    for i in (0..dirs.len()).rev() {
        if let Some(p) = dirs[i].parent {
            dirs[p].size += dirs[i].size;
        }
    }

    Scan {
        dirs,
        roots: root_idx,
        files: shared.files.into_inner(),
    }
}
