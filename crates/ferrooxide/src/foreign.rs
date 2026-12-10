//! Foreign code for DPI-C imports: libraries named with `-sv_lib` (under `-sv_root`, IEEE
//! 1800-2017 35.3's command-line convention), shared libraries on the command line, and C
//! and C++ sources on it, compiled into one library first (`cc`/`c++`, or `$CC`/`$CXX`).

use ferrooxide_front::ast::{DataType, Item, Module, RealKw, TypeKind};
use std::collections::HashMap;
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

    /// Compile the sources and load every library, in the order: the exports of `modules`
    /// (a shim defining them, built first so the libraries find them), `-sv_lib`, shared
    /// files, the compiled sources.
    pub fn load(&self, modules: &[Module]) -> Result<(), String> {
        let mut typedefs = HashMap::new();
        for m in modules {
            find_typedefs(&m.items, &mut typedefs);
        }
        let mut exports = Vec::new();
        for m in modules {
            find_exports(&m.items, &typedefs, &mut exports);
        }
        // the variadic VPI functions (C), for the libraries that call them; without a C
        // compiler, libraries that do not load
        {
            let dir = std::env::temp_dir().join(format!("ferrooxide-vpi-{}", std::process::id()));
            let r = build_vpi_shim(&dir).and_then(|lib| ferrooxide_rt::dpi::load(&lib.to_string_lossy()));
            let _ = std::fs::remove_dir_all(&dir);
            if let (Err(e), false) = (r, self.sources.is_empty()) {
                return Err(e);
            }
        }
        if !exports.is_empty() {
            let dir = std::env::temp_dir().join(format!("ferrooxide-dpi-exports-{}", std::process::id()));
            let r = build_shim(&dir, &exports).and_then(|lib| ferrooxide_rt::dpi::load(&lib.to_string_lossy()));
            let _ = std::fs::remove_dir_all(&dir);
            r?;
            ferrooxide_rt::dpi::set_export_names(exports.into_iter().map(|e| e.0).collect());
        }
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
        write_headers(dir)?;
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

/// The scalar typedefs among `items` (in generate blocks too), by name.
fn find_typedefs<'m>(items: &'m [Item], out: &mut HashMap<&'m str, &'m DataType>) {
    for it in items {
        match it {
            Item::Typedef(t) if t.dims.is_empty() && t.heap.is_empty() => {
                out.entry(&t.name).or_insert(&t.ty);
            }
            Item::GenFor { items, .. } | Item::GenBlock { items, .. } => find_typedefs(items, out),
            Item::GenIf { then_items, else_items, .. } => {
                find_typedefs(then_items, out);
                find_typedefs(else_items, out);
            }
            Item::GenCase { arms, .. } => {
                for a in arms {
                    find_typedefs(&a.2, out);
                }
            }
            _ => {}
        }
    }
}

/// `t` is real, realtime or shortreal (through typedefs named in `typedefs`).
fn is_real(t: &DataType, typedefs: &HashMap<&str, &DataType>, depth: u32) -> bool {
    match &t.kind {
        TypeKind::Real(RealKw::Real | RealKw::Shortreal | RealKw::Realtime) => true,
        TypeKind::Named { name, .. } if depth < 32 => typedefs.get(name.as_str()).is_some_and(|x| is_real(x, typedefs, depth + 1)),
        _ => false,
    }
}

/// The exports among `items` (in generate blocks too) not yet in `out`: (C name, the
/// function returns a real or shortreal).
fn find_exports(items: &[Item], typedefs: &HashMap<&str, &DataType>, out: &mut Vec<(String, bool)>) {
    for it in items {
        match it {
            Item::DpiExport(e) => {
                if out.iter().any(|x| x.0 == e.c_name) {
                    continue;
                }
                let float = items.iter().any(|x| matches!(x, Item::Subroutine(f) if f.name == e.name && f.ret.as_ref().is_some_and(|t| is_real(t, typedefs, 0))));
                out.push((e.c_name.clone(), float));
            }
            Item::GenFor { items, .. } | Item::GenBlock { items, .. } => find_exports(items, typedefs, out),
            Item::GenIf { then_items, else_items, .. } => {
                find_exports(then_items, typedefs, out);
                find_exports(else_items, typedefs, out);
            }
            Item::GenCase { arms, .. } => {
                for a in arms {
                    find_exports(&a.2, typedefs, out);
                }
            }
            _ => {}
        }
    }
}

/// `svdpi.h`, `vpi_user.h` and `sv_vpi_user.h` into `dir`, for foreign code to include.
fn write_headers(dir: &Path) -> Result<(), String> {
    for (n, t) in [("svdpi.h", ferrooxide_rt::dpi::SVDPI_H), ("vpi_user.h", ferrooxide_rt::vpi::VPI_USER_H), ("sv_vpi_user.h", ferrooxide_rt::vpi::SV_VPI_USER_H), ("veriuser.h", ferrooxide_rt::vpi::VERIUSER_H)] {
        std::fs::write(dir.join(n), t).map_err(|e| format!("cannot write {n}: {e}"))?;
    }
    Ok(())
}

/// Compile the variadic VPI functions (`vpi::VPI_SHIM_C`) into `dir/vpi.so`.
fn build_vpi_shim(dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create '{}': {e}", dir.display()))?;
    write_headers(dir)?;
    let src = dir.join("vpi_shim.c");
    std::fs::write(&src, ferrooxide_rt::vpi::VPI_SHIM_C).map_err(|e| format!("cannot write the VPI shim: {e}"))?;
    let lib = dir.join("vpi.so");
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    run(Command::new(&cc).args(["-shared", "-fPIC", "-O1", "-I"]).arg(dir).arg("-o").arg(&lib).arg(&src), &cc)?;
    Ok(lib)
}

/// Compile the C shim defining the exported functions (`dpi::export_shim`) into
/// `dir/exports.so`.
fn build_shim(dir: &Path, exports: &[(String, bool)]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create '{}': {e}", dir.display()))?;
    let src = dir.join("exports.c");
    std::fs::write(&src, ferrooxide_rt::dpi::export_shim(exports)).map_err(|e| format!("cannot write the export shim: {e}"))?;
    let lib = dir.join("exports.so");
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    run(Command::new(&cc).args(["-shared", "-fPIC", "-O1", "-o"]).arg(&lib).arg(&src), &cc)?;
    Ok(lib)
}

/// Run a compiler command; its own messages go to stderr.
fn run(cmd: &mut Command, tool: &str) -> Result<(), String> {
    match cmd.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err("compiling the foreign code failed".into()),
        Err(e) => Err(format!("cannot run the C compiler '{tool}': {e}")),
    }
}
