//! Foreign code for DPI-C imports: libraries named with `-sv_lib` (under `-sv_root`, IEEE
//! 1800-2017 35.3's command-line convention), shared libraries on the command line, and C
//! and C++ sources on it, compiled into one library first (`cc`/`c++`, or `$CC`/`$CXX`).

use std::path::{Path, PathBuf};
use std::process::Command;

/// The foreign code a command line names.
#[derive(Default, Clone, Debug)]
pub struct Foreign {
    /// `-sv_root`: the directory of `-sv_lib` libraries named without a directory
    pub root: Option<PathBuf>,
    /// `-sv_lib` names (without the platform's suffix)
    pub libs: Vec<String>,
    /// shared libraries given as files
    pub shared: Vec<PathBuf>,
    /// C and C++ sources
    pub sources: Vec<PathBuf>,
}

/// A C or C++ source or a shared library: a file the simulator does not parse.
pub fn is_foreign(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()), Some("c" | "cc" | "cpp" | "cxx" | "C" | "so"))
}

impl Foreign {
    /// Take a file given on the command line.
    pub fn add_file(&mut self, p: PathBuf) {
        if p.extension().is_some_and(|e| e == "so") {
            self.shared.push(p);
        } else {
            self.sources.push(p);
        }
    }

    /// Nothing to load.
    pub fn is_empty(&self) -> bool {
        self.libs.is_empty() && self.shared.is_empty() && self.sources.is_empty()
    }

    /// Compile the sources and load every library, in the order: `-sv_lib`, shared files, the
    /// compiled sources.
    pub fn load(&self) -> Result<(), String> {
        for l in &self.libs {
            let mut p = PathBuf::from(format!("{l}.so"));
            if let (Some(r), true) = (&self.root, p.is_relative()) {
                p = r.join(p);
            }
            ferrooxide_rt::dpi::load(&p.to_string_lossy())?;
        }
        for p in &self.shared {
            ferrooxide_rt::dpi::load(&p.to_string_lossy())?;
        }
        if !self.sources.is_empty() {
            let dir = std::env::temp_dir().join(format!("ferrooxide-dpi-{}", std::process::id()));
            let r = self.build(&dir).and_then(|lib| ferrooxide_rt::dpi::load(&lib.to_string_lossy()));
            // (a loaded library stays mapped without its file)
            let _ = std::fs::remove_dir_all(&dir);
            r?;
        }
        Ok(())
    }

    /// Compile the sources into `dir/dpi.so` (with `svdpi.h` there to include).
    fn build(&self, dir: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create '{}': {e}", dir.display()))?;
        std::fs::write(dir.join("svdpi.h"), ferrooxide_rt::dpi::SVDPI_H).map_err(|e| format!("cannot write svdpi.h: {e}"))?;
        let cpp = |p: &PathBuf| !p.extension().is_some_and(|e| e == "c");
        let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
        let cxx = std::env::var("CXX").unwrap_or_else(|_| "c++".into());
        let mut objs = Vec::new();
        for (k, src) in self.sources.iter().enumerate() {
            let obj = dir.join(format!("{k}.o"));
            let tool = if cpp(src) { &cxx } else { &cc };
            run(Command::new(tool).args(["-c", "-fPIC", "-O2", "-I"]).arg(dir).arg("-o").arg(&obj).arg(src), tool)?;
            objs.push(obj);
        }
        let lib = dir.join("dpi.so");
        let tool = if self.sources.iter().any(cpp) { &cxx } else { &cc };
        run(Command::new(tool).arg("-shared").arg("-o").arg(&lib).args(&objs), tool)?;
        Ok(lib)
    }
}

/// Run a compiler command; its own messages go to stderr.
fn run(cmd: &mut Command, tool: &str) -> Result<(), String> {
    match cmd.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err("compiling the foreign code failed".into()),
        Err(e) => Err(format!("cannot run the C compiler '{tool}': {e}")),
    }
}
