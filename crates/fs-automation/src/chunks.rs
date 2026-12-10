//! Compiled scripts kept between runs: Aegisub 3.5.1's `?cache/auto4cache`.
//!
//! Every script has a Lua state of its own, so each one compiles the modules it requires
//! itself, and MoonScript compiles slowly: with DependencyControl a script pulls in some fifty
//! `.moon` files, and compiling them was most of the time it took to load the autoload folder.
//! A file that loaded once is kept here as LuaJIT bytecode (with its debug information, so
//! errors name the same lines) and, for MoonScript, the table that maps the compiled lines back
//! to the source.
//!
//! Aegisub tells a changed source by its modification time, size and inode. Here the entry is
//! keyed by the source text itself, with what compiled it (the Lua build, the program's
//! version, and the bundled MoonScript for a `.moon` file), so a file restored with an old date
//! or edited within the clock's resolution is never served stale. The entry carries a checksum:
//! LuaJIT does not verify bytecode, and a file cut short by a full disk must not reach it.
//!
//! One entry per source path: a changed file replaces its own. Every failure is a miss or a
//! skipped write; nothing here can fail a script.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAGIC: &[u8; 8] = b"FSLUAC1\n";
/// magic, key, checksum, the two lengths
const HEADER: usize = 8 + 16 + 16 + 4 + 4;

/// 128-bit FNV-1a over the parts, each ended by its length so that no two splits of the same
/// bytes agree.
pub(crate) fn digest(parts: &[&[u8]]) -> u128 {
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    let mut h: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u128::from(*b)).wrapping_mul(PRIME);
        }
    };
    for p in parts {
        eat(p);
        eat(&(p.len() as u64).to_le_bytes());
    }
    h
}

/// What a state compiles with, and where its compiled files go.
pub(crate) struct Cache {
    dir: PathBuf,
    /// The Lua build and the program: bytecode is good for the build that wrote it.
    vm: String,
    /// The bundled MoonScript compiler, by its text; read when the first `.moon` file loads.
    moonscript: PathBuf,
    moon: std::cell::OnceCell<Option<u128>>,
}

/// A compiled file as stored.
pub(crate) struct Entry {
    pub chunk: Vec<u8>,
    /// MoonScript's line table as the prelude packs it; empty for a Lua file.
    pub lines: Vec<u8>,
}

impl Cache {
    pub fn new(dir: PathBuf, vm: String, moonscript: PathBuf) -> Cache {
        Cache {
            dir,
            vm: format!("{vm}/{}", env!("CARGO_PKG_VERSION")),
            moonscript,
            moon: std::cell::OnceCell::new(),
        }
    }

    /// The key of `source` at `path`, or nothing when it cannot be cached (a `.moon` file
    /// while the compiler's own file cannot be read).
    fn key(&self, path: &str, source: &[u8], moon: bool) -> Option<u128> {
        let compiler = if moon {
            let id = *self.moon.get_or_init(|| {
                let text = std::fs::read(&self.moonscript).ok()?;
                Some(digest(&[&text]))
            });
            id?.to_le_bytes().to_vec()
        } else {
            Vec::new()
        };
        Some(digest(&[
            self.vm.as_bytes(),
            path.as_bytes(),
            &compiler,
            source,
        ]))
    }

    /// `<stem>-<hash of the path>.luac`: readable in a file manager, one per source path.
    fn file(&self, path: &str) -> PathBuf {
        let stem: String = Path::new(path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .take(40)
            .collect();
        let h = digest(&[path.as_bytes()]) as u64;
        self.dir.join(format!("{stem}-{h:016x}.luac"))
    }

    pub fn get(&self, path: &str, source: &[u8], moon: bool) -> Option<Entry> {
        let key = self.key(path, source, moon)?;
        let data = std::fs::read(self.file(path)).ok()?;
        let (head, body) = data.split_at_checked(HEADER)?;
        let n = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap()) as usize;
        let (lines, chunk) = (n(40), n(44));
        if &head[..8] != MAGIC
            || head[8..24] != key.to_le_bytes()
            || lines.checked_add(chunk) != Some(body.len())
            || head[24..40] != digest(&[body]).to_le_bytes()
        {
            return None;
        }
        Some(Entry {
            lines: body[..lines].to_vec(),
            chunk: body[lines..].to_vec(),
        })
    }

    /// Written beside its place and renamed into it, under a name no other writer has: the
    /// states of twenty scripts loading side by side all compile the same module the first time.
    pub fn put(&self, path: &str, source: &[u8], moon: bool, entry: &Entry) {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let Some(key) = self.key(path, source, moon) else {
            return;
        };
        let (Ok(lines), Ok(chunk)) = (
            u32::try_from(entry.lines.len()),
            u32::try_from(entry.chunk.len()),
        ) else {
            return;
        };
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let file = self.file(path);
        let tmp = file.with_extension(format!(
            "{}-{}.tmp",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let body = [entry.lines.as_slice(), entry.chunk.as_slice()].concat();
        let write = || -> std::io::Result<()> {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(MAGIC)?;
            f.write_all(&key.to_le_bytes())?;
            f.write_all(&digest(&[&body]).to_le_bytes())?;
            f.write_all(&lines.to_le_bytes())?;
            f.write_all(&chunk.to_le_bytes())?;
            f.write_all(&body)?;
            drop(f);
            std::fs::rename(&tmp, &file)
        };
        if write().is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache(dir: &Path, vm: &str) -> Cache {
        std::fs::write(dir.join("moonscript.lua"), "compiler one").unwrap();
        Cache::new(
            dir.join("auto4cache"),
            vm.into(),
            dir.join("moonscript.lua"),
        )
    }

    #[test]
    fn digest_tells_the_parts_apart() {
        assert_ne!(digest(&[b"ab", b"c"]), digest(&[b"a", b"bc"]));
        assert_ne!(digest(&[b"abc"]), digest(&[b"abc", b""]));
        assert_eq!(digest(&[b"abc"]), digest(&[b"abc"]));
    }

    #[test]
    fn an_entry_serves_only_what_it_was_made_from() {
        let dir = tempfile::tempdir().unwrap();
        let c = cache(dir.path(), "LuaJIT 2.1");
        let e = Entry {
            chunk: b"\x1bLJ code".to_vec(),
            lines: b"1:5,2:9".to_vec(),
        };
        assert!(c.get("/s/a.moon", b"x = 1", true).is_none());
        c.put("/s/a.moon", b"x = 1", true, &e);
        let got = c.get("/s/a.moon", b"x = 1", true).unwrap();
        assert_eq!((got.chunk, got.lines), (e.chunk.clone(), e.lines.clone()));
        // another text, another path, another Lua build
        assert!(c.get("/s/a.moon", b"x = 2", true).is_none());
        assert!(c.get("/s/b.moon", b"x = 1", true).is_none());
        let other = Cache::new(
            dir.path().join("auto4cache"),
            "LuaJIT 2.2".into(),
            dir.path().join("moonscript.lua"),
        );
        assert!(other.get("/s/a.moon", b"x = 1", true).is_none());
        // another MoonScript compiler: the .moon files are stale, the .lua ones are not
        c.put("/s/a.lua", b"x = 1", false, &e);
        std::fs::write(dir.path().join("moonscript.lua"), "compiler two").unwrap();
        let newer = Cache::new(
            dir.path().join("auto4cache"),
            "LuaJIT 2.1".into(),
            dir.path().join("moonscript.lua"),
        );
        assert!(newer.get("/s/a.moon", b"x = 1", true).is_none());
        assert!(newer.get("/s/a.lua", b"x = 1", false).is_some());
        // a changed file replaces its own entry
        c.put("/s/a.lua", b"x = 3", false, &e);
        assert!(c.get("/s/a.lua", b"x = 1", false).is_none());
        assert!(c.get("/s/a.lua", b"x = 3", false).is_some());
        let files = std::fs::read_dir(dir.path().join("auto4cache")).unwrap();
        assert_eq!(files.count(), 2);
    }

    #[test]
    fn a_damaged_entry_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let c = cache(dir.path(), "LuaJIT 2.1");
        let e = Entry {
            chunk: vec![7; 100],
            lines: Vec::new(),
        };
        c.put("/s/a.lua", b"src", false, &e);
        let file = c.file("/s/a.lua");
        let whole = std::fs::read(&file).unwrap();
        for cut in [0, 7, HEADER - 1, HEADER, whole.len() - 1] {
            std::fs::write(&file, &whole[..cut]).unwrap();
            assert!(c.get("/s/a.lua", b"src", false).is_none(), "cut at {cut}");
        }
        let mut flipped = whole.clone();
        *flipped.last_mut().unwrap() ^= 1;
        std::fs::write(&file, &flipped).unwrap();
        assert!(c.get("/s/a.lua", b"src", false).is_none());
        std::fs::write(&file, &whole).unwrap();
        assert!(c.get("/s/a.lua", b"src", false).is_some());
        // no cache directory to write to: nothing happens
        let nowhere = Cache::new(file.join("under a file"), "vm".into(), PathBuf::new());
        nowhere.put("/s/a.lua", b"src", false, &e);
        assert!(nowhere.get("/s/a.lua", b"src", false).is_none());
        assert!(nowhere.get("/s/a.moon", b"src", true).is_none());
    }
}
