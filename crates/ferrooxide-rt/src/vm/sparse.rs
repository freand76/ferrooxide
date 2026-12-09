//! Sparse storage of large unpacked arrays (`SignalInfo::sparse`): the elements written so
//! far, in pages made on the first write of a value other than the initial one; every
//! other element reads as the initial value, the one element the array's memory holds.

use super::*;

/// Elements per page.
const PAGE: usize = 1024;

/// The written pages of one sparse array, by page number.
#[derive(Default)]
pub(super) struct Pages {
    /// page number -> the page's elements (each `2 * nw(width)` words)
    pages: HashMap<u32, Box<[u64]>>,
}

impl Sim {
    /// Signal `sig` is a sparse array.
    #[inline]
    pub(super) fn is_sparse(&self, sig: u32) -> bool {
        (sig as usize) < self.prog.signals.len() && self.prog.signals[sig as usize].sparse
    }

    /// The words of element `e` of sparse array `sig` (value words, then unknown words).
    pub(super) fn sparse_elem(&self, sig: u32, e: u32) -> &[u64] {
        let r = self.sigs[sig as usize];
        let ew = 2 * nw(r.width);
        let (p, k) = (e as usize / PAGE, e as usize % PAGE);
        match self.sparse.get(&r.slot).and_then(|x| x.pages.get(&(p as u32))) {
            Some(pg) => &pg[k * ew..(k + 1) * ew],
            None => &self.mem[r.slot as usize..r.slot as usize + ew],
        }
    }

    /// Set element `e` of sparse array `sig` to `v` (value words, then unknown words);
    /// true if it changed.
    pub(super) fn sparse_set(&mut self, sig: u32, e: u32, v: &[u64]) -> bool {
        if self.sparse_elem(sig, e) == v {
            return false;
        }
        let r = self.sigs[sig as usize];
        let ew = 2 * nw(r.width);
        let (p, k) = (e as usize / PAGE, e as usize % PAGE);
        let init = &self.mem[r.slot as usize..r.slot as usize + ew];
        let pg = self.sparse.entry(r.slot).or_default().pages.entry(p as u32).or_insert_with(|| init.repeat(PAGE).into_boxed_slice());
        pg[k * ew..(k + 1) * ew].copy_from_slice(v);
        true
    }

    /// `apply` to an element of a sparse array: the whole element, or bits `lsb .. lsb+w` of
    /// it from bit `soff` of `src` (`ns` words per plane).
    pub(super) fn sparse_apply(&mut self, sig: u32, res: Res, src: &[u64], ns: usize) {
        let r = self.sigs[sig as usize];
        let n = nw(r.width);
        let (e, mut cur) = match res {
            Res::Elem(e) | Res::ElemBits { e, .. } => (e, self.sparse_elem(sig, e).to_vec()),
            _ => unreachable!("sparse_apply of a whole signal"),
        };
        match res {
            Res::ElemBits { lsb, w, soff, .. } => {
                for plane in 0..2 {
                    let mut i = 0;
                    while i < w {
                        let len = (w - i).min(64);
                        let v = ops::get_bits(src, plane * ns, soff + i, len);
                        ops::set_bits(&mut cur, plane * n, lsb + i, len, v);
                        i += len;
                    }
                }
            }
            _ => cur.copy_from_slice(&src[..2 * n]),
        }
        if self.sparse_set(sig, e, &cur) {
            self.notify_elem(sig, e);
        }
    }
}
