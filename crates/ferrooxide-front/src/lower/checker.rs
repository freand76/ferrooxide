//! Checkers (IEEE 1800-2017 17): an instance is the checker's body expanded where it is
//! instantiated, as a named generate block, with each formal argument standing for its
//! actual one (lowered where the instance is, as for a named sequence's arguments).

use super::Lower;
use crate::ast::*;
use crate::syntax::tree as t;
use crate::Result;

impl Lower {
    /// The checkers of all files, by name (an instance may come before the declaration).
    pub(crate) fn collect_checkers(&mut self, files: &[t::SourceFile]) {
        for f in files {
            for d in &f.items {
                if let t::Description::Module(m) = d {
                    if m.kind == t::ModuleKind::Checker && !m.extern_ {
                        self.checkers.insert(m.name.clone(), std::rc::Rc::new(m.clone()));
                    }
                }
            }
        }
    }

    /// Instances of a checker: each one's body into `items`. False if `i` instantiates no
    /// checker.
    pub(crate) fn checker_instances(&mut self, i: &t::Instances, items: &mut Vec<Item>) -> Result<bool> {
        let Some(d) = self.checkers.get(&i.module).cloned() else { return Ok(false) };
        if i.params.is_some() {
            return self.unsupported(i.loc, "a parameter of a checker instance");
        }
        let ports: &[t::TfPort] = match &d.ports {
            t::Ports::Checker(p) => p,
            t::Ports::None => &[],
            _ => return self.err(d.loc, "a checker's arguments are declared with their types"),
        };
        if d.params.is_some() {
            return self.unsupported(d.loc, "a parameterized checker");
        }
        for x in &i.insts {
            if !x.dims.is_empty() {
                return self.unsupported(x.loc, "an array of checker instances");
            }
            let name = match &x.name {
                Some(n) => self.name(n, x.loc),
                None => {
                    self.unnamed += 1;
                    format!("${}${}", i.module, self.unnamed)
                }
            };
            let env = self.checker_args(ports, &x.conns, &i.module, x.loc)?;
            // (its default clocking, disable iff, named sequences and properties: its own; the
            // instance's are not in its scope)
            let saved = self.sva_scope();
            self.clear_sva_scope();
            let depth = self.sva.env.len();
            if depth > 64 {
                return self.err(x.loc, "checker instances nested too deeply (a recursive checker?)");
            }
            self.sva.env.push(env);
            self.sva.checker_frames.push(depth);
            let refs: Vec<&t::Item> = d.items.iter().collect();
            let mut body = Vec::new();
            self.in_generate += 1;
            let r = self.item_list(&refs, &mut body);
            self.in_generate -= 1;
            self.sva.checker_frames.pop();
            self.sva.env.truncate(depth);
            self.set_sva_scope(saved);
            r?;
            let one = Expr::new(ExprKind::Num(dec(1)), x.loc);
            items.push(Item::GenIf { cond: one, then_items: body, then_name: Some(name), else_items: Vec::new(), else_name: None, direct: false, line: x.loc });
        }
        Ok(true)
    }

    /// The actual arguments of a checker instance by formal name: by order, by name, `.n`
    /// and `.*`; a default for each one not given (`$inferred_clock`: the clock of the
    /// instance's default clocking, `$inferred_disable`: its `default disable iff`, 17.2).
    fn checker_args(&mut self, ports: &[t::TfPort], conns: &[t::PortConn], name: &str, loc: t::Loc) -> Result<std::collections::HashMap<String, t::Expr>> {
        let mut args = Vec::new();
        let mut wild = false;
        for c in conns {
            args.push(match c {
                t::PortConn::Positional(e) => t::Arg::Pos(e.clone()),
                t::PortConn::Named(n, Some(e)) => t::Arg::Named(n.clone(), e.clone()),
                t::PortConn::Named(n, None) => t::Arg::Named(n.clone(), Some(t::Expr::new(t::ExprKind::Ident(n.clone()), loc))),
                t::PortConn::Wildcard => {
                    wild = true;
                    continue;
                }
            });
        }
        // (`.*`: each formal not named otherwise, by a name of the instance's scope, unless
        // it has a default)
        if wild {
            for p in ports {
                let given = args.iter().any(|a| matches!(a, t::Arg::Named(n, _) if *n == p.name));
                if !given && p.default.is_none() {
                    args.push(t::Arg::Named(p.name.clone(), Some(t::Expr::new(t::ExprKind::Ident(p.name.clone()), loc))));
                }
            }
        }
        for p in ports {
            if p.dir.is_some_and(|d| d != t::Dir::Input) {
                return self.unsupported(p.loc, "an output argument of a checker");
            }
        }
        let mut env = self.bind_formals(ports, &args, name, loc)?;
        for a in env.values_mut() {
            let t::ExprKind::SysCall { name: f, args, .. } = &a.kind else { continue };
            if !args.is_empty() {
                continue;
            }
            match f.as_str() {
                "$inferred_clock" => {
                    let Some(ev) = self.default_clock() else {
                        return self.err(loc, "$inferred_clock without a default clocking where the checker is instantiated");
                    };
                    *a = t::Expr::new(t::ExprKind::EventArg(Box::new(ev)), a.loc);
                }
                "$inferred_disable" => {
                    let zero = crate::lexer::Number { size: Some(1), signed: false, base: 2, based: true, digits: "0".into(), fill: false };
                    *a = self.default_disable().unwrap_or_else(|| t::Expr::new(t::ExprKind::Num(zero), a.loc));
                }
                _ => {}
            }
        }
        Ok(env)
    }
}
