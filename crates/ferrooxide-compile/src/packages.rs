//! Packages: imports, exports and the wildcard import rules (IEEE 1800-2017 26.3, 26.6).

use crate::*;
use std::collections::HashMap;

impl<'a> Compiler<'a> {
    /// Scope `s` declares `n` itself (a variable, parameter, constant, subroutine, type or
    /// class; not a name it imports).
    pub(crate) fn declares(&self, s: usize, n: &str) -> bool {
        let sc = &self.scopes[s];
        sc.syms.contains_key(n) || sc.funcs.contains_key(n) || sc.typedefs.contains_key(n) || self.classes.by_name.contains_key(&(s, n.to_string()))
    }

    /// The scope declaring `n` as package scope `ps` provides it: `ps`, or the package it
    /// exports `n` from.
    pub(crate) fn pkg_origin(&self, ps: usize, n: &str) -> Option<usize> {
        if self.declares(ps, n) {
            return Some(ps);
        }
        self.scopes[ps].exported.get(n).copied()
    }

    /// The scope `P::n` finds `n` in, where `P` names scope `ps`: the package that declares
    /// `n` when P exports it.
    pub(crate) fn member_scope(&self, ps: usize, n: &str) -> usize {
        self.scopes[ps].exported.get(n).copied().unwrap_or(ps)
    }

    /// The imports of a module's, package's or block's scope `b`, of the packages
    /// elaborated so far; `check`: report an import of a name the package neither
    /// declares nor exports.
    pub(crate) fn scope_imports(&mut self, imports: &[Import], b: usize, check: bool) -> R<()> {
        for im in imports {
            let Some(&ps) = self.hier.pkg_scopes.get(&im.package) else { continue };
            match &im.name {
                None => {
                    if !self.scopes[b].imports.contains(&ps) {
                        self.scopes[b].imports.push(ps);
                    }
                    // and the names it exports, from the packages that declare them
                    let mut ex: Vec<(String, usize)> = self.scopes[ps].exported.iter().map(|(n, &o)| (n.clone(), o)).collect();
                    ex.sort();
                    for (n, o) in ex {
                        self.scopes[b].name_imports.entry(n).or_insert(o);
                    }
                }
                Some(n) => {
                    let Some(o) = self.pkg_origin(ps, n) else {
                        if !check {
                            continue;
                        }
                        self.line = im.line;
                        return self.err(format!("'{n}' is not declared in or exported by package '{}'", im.package));
                    };
                    self.scopes[b].name_imports.insert(n.clone(), o);
                }
            }
        }
        Ok(())
    }

    /// The names package `m` (elaborated in scope `ps`) exports (26.6): an exported name must
    /// be imported into the package, explicitly, or through a wildcard import and then not
    /// declared in the package itself; `P::*` and `*::*` export the names imported
    /// explicitly and those of wildcard imports the package uses.
    pub(crate) fn package_exports(&mut self, m: &Module, ps: usize) -> R<()> {
        if m.exports.is_empty() {
            return Ok(());
        }
        let saved = std::mem::replace(&mut self.file, m.file.clone());
        let mut explicit: Vec<(&str, &str, usize)> = Vec::new();
        let mut wildcard: Vec<(&str, usize)> = Vec::new();
        for i in &m.imports {
            let Some(&vs) = self.hier.pkg_scopes.get(&i.package) else { continue };
            match &i.name {
                Some(n) => explicit.extend(self.pkg_origin(vs, n).map(|o| (i.package.as_str(), n.as_str(), o))),
                None => wildcard.push((i.package.as_str(), vs)),
            }
        }
        let mut out: HashMap<String, usize> = HashMap::new();
        for ex in &m.exports {
            self.line = ex.line;
            let all = ex.package == "*";
            let Some(name) = &ex.name else {
                if !all && !explicit.iter().any(|e| e.0 == ex.package) && !wildcard.iter().any(|w| w.0 == ex.package) {
                    return self.err(format!("package '{}' is not imported here", ex.package));
                }
                for (via, n, o) in &explicit {
                    if all || *via == ex.package {
                        out.insert(n.to_string(), *o);
                    }
                }
                for (_, vs) in wildcard.iter().filter(|w| all || w.0 == ex.package) {
                    for n in m.refs.iter().filter(|n| !self.declares(ps, n)) {
                        if let Some(o) = self.pkg_origin(*vs, n) {
                            out.entry(n.clone()).or_insert(o);
                        }
                    }
                }
                continue;
            };
            let o = match explicit.iter().find(|e| e.0 == ex.package && e.1 == name) {
                Some(e) => Some(e.2),
                None => match wildcard.iter().find(|w| w.0 == ex.package) {
                    Some((_, vs)) if !self.declares(ps, name) => self.pkg_origin(*vs, name),
                    _ => None,
                },
            };
            let Some(o) = o else {
                return self.err(format!("'{}::{name}' is not imported into this package", ex.package));
            };
            out.insert(name.clone(), o);
        }
        self.scopes[ps].exported = out;
        self.file = saved;
        Ok(())
    }

    /// The wildcard import rules of 26.3 for module `m` (its scope `sid`, its items
    /// elaborated): a name it uses before declaring it, which a wildcard import provides,
    /// must come from one package only, and the module may not declare it later.
    pub(crate) fn check_wild_uses(&mut self, m: &'a Module, sid: usize) -> R<()> {
        if m.wild_uses.is_empty() || !self.hier.wild_checked.insert(m as *const Module as usize) {
            return Ok(());
        }
        let wild: Vec<(&str, usize)> = m.imports.iter().filter(|i| i.name.is_none()).filter_map(|i| Some((i.package.as_str(), *self.hier.pkg_scopes.get(&i.package)?))).collect();
        for (n, line) in &m.wild_uses {
            let mut from: Vec<(&str, usize)> = Vec::new();
            for &(p, ps) in &wild {
                if let Some(o) = self.pkg_origin(ps, n) {
                    if !from.iter().any(|f| f.1 == o) {
                        from.push((p, o));
                    }
                }
            }
            let Some(&(p, _)) = from.first() else { continue };
            self.line = *line;
            if let Some(&(q, _)) = from.get(1) {
                return self.err(format!("'{n}' is imported from both package '{p}' and package '{q}'"));
            }
            if self.declares(sid, n) {
                return self.err(format!("'{n}' is used here through the import of package '{p}', but the module declares it later"));
            }
        }
        Ok(())
    }
}
