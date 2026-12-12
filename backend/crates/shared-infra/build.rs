//! Migrations are embedded when this crate is compiled; a changed file must compile it again.
fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
