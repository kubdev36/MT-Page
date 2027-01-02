// `sqlx::migrate!` (lib.rs, MIGRATOR) reads backend/migrations when this crate is compiled. Without this a new
// migration file does not make Cargo compile it again, and a build that looks up to date runs without it.
fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
