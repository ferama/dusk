# dusk

Cosa occupa spazio su disco: scansione parallela e albero con barre.
Funziona su macOS, Linux e Windows, senza dipendenze esterne.

```
$ dusk
Disco  ██████████████████████░░░░░░░░ 74%   339 GB usati · 121 GB liberi · 460 GB totali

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

2662906 file analizzati in 9.0 s
```

## Uso

```
dusk                      # home + cartelle di sistema principali
dusk ~/projects           # una cartella
dusk -m 1G -d 6 ~/Library # soglia più bassa, più livelli
dusk --help
```

- Le cartelle sopra `--min` (default 5G) diventano rami dell'albero.
- Le sottocartelle tra `--note-min` (default 1G) e `--min` compaiono in grigio tra parentesi.
- Le catene con un solo figlio che contiene quasi tutto vengono compresse (`dist/clips`).
- Colori disattivabili con `NO_COLOR=1`.

Cartelle analizzate senza argomenti:

| Sistema | Cartelle |
|---|---|
| macOS | `~`, `/private/tmp`, `/Applications`, `/opt`, `/Library`, `/private/var` |
| Linux | `~`, `/usr`, `/var`, `/opt`, `/tmp`, `/srv`, `/snap` |
| Windows | `%USERPROFILE%`, `%ProgramFiles%`, `%ProgramFiles(x86)%`, `%ProgramData%`, `%SystemRoot%` |

## Come fa a essere veloce

- **Pool di thread** (default 32) su una coda di cartelle condivisa: la
  scansione è limitata dalla latenza delle chiamate di sistema, non dalla CPU.
- **macOS**: `getattrlistbulk(2)` legge nome, tipo, inode, link e spazio
  allocato di centinaia di voci per chiamata di sistema, invece di una `lstat`
  per file.
- **Linux**: il tipo delle voci arriva da `getdents` (`d_type`), poi una
  `statx` relativa alla cartella aperta per i file.
- **Windows**: `FindFirstFile`/`FindNextFile` restituiscono già dimensione e
  attributi, nessuna chiamata in più per file.
- Solo le cartelle fino a `--depth` vengono tenute in memoria; quelle più
  profonde sommano i byte nell'antenato.

Su un Mac con ~2,7 milioni di file: circa 6x più veloce di `du -xk -d 4`.

## Semantica

Come `du -x`:

- **spazio allocato** su disco (macOS e Linux); su Windows la dimensione
  logica, perché quella allocata richiederebbe una chiamata per file;
- resta sul **filesystem di partenza**; su Windows i junction e i mount point
  non vengono seguiti;
- i file con più **hard link** vengono contati una volta sola (macOS e Linux);
- i link simbolici non vengono seguiti;
- le cartelle non leggibili senza permessi vengono saltate.

## Installazione

Binari pronti per macOS, Linux e Windows (x86_64 e arm64) nelle
[release](https://github.com/ferama/dusk/releases): scarica l'archivio, estrai
`dusk` (o `dusk.exe`) e mettilo nel PATH.

Da sorgente:

```
cargo install --git https://github.com/ferama/dusk
```

oppure da un clone:

```
cargo install --path .
```

### Cross-compilazione

```
# Linux statico
cargo build --release --target x86_64-unknown-linux-musl

# Windows (con mingw-w64)
cargo build --release --target x86_64-pc-windows-gnu \
  --config 'target.x86_64-pc-windows-gnu.linker="x86_64-w64-mingw32-gcc"'
```

Nessuna dipendenza esterna: le chiamate di sistema sono dichiarate a mano in
[`src/sys.rs`](src/sys.rs).

### Rilasciare una versione

Aggiorna `version` in `Cargo.toml`, poi:

```
git tag v0.2.0 && git push origin v0.2.0
```

Il workflow `Release` compila per tutte le piattaforme e pubblica la release
con archivi e `SHA256SUMS`. Il tag deve coincidere con la versione in
`Cargo.toml`.

## Licenza

MIT, vedi [LICENSE](LICENSE).
