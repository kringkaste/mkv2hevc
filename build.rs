//! The locale files are embedded by a macro, so Cargo has to watch them explicitly.
fn main() {
    println!("cargo:rerun-if-changed=locales");
}
