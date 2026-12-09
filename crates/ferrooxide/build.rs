//! Link flags: the program's symbols visible to the libraries it loads (the `svdpi.h`
//! functions DPI-C code calls, IEEE 1800-2017 annex I).

fn main() {
    println!("cargo:rustc-link-arg-bins=-rdynamic");
}
